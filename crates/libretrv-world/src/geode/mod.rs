//! Runs the Geode caves: one world per cave instance ([`libretrv_store::WorldKind::GeodeCave`],
//! world type 16 Discovery on the wire), made when a cave portal of the geode hub finds none to
//! join.

pub mod behaviours;
pub mod care;
pub mod clouds;
pub mod coins;
pub mod companion;
pub mod data;
pub mod drain;
pub mod events;
pub mod explorer;
pub mod falls;
pub mod flowers;
pub mod gather;
pub mod ground;
pub mod hooks;
pub mod loadout;
pub mod ncharge;
pub mod refusal;
pub mod reveal;
pub mod spawners;
pub mod stations;
pub mod throws;
pub mod tiers;
pub mod timed_loot;
pub mod tools;
pub mod turrets;
pub mod visits;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Instant;

use libretrv_store::{AccountId, WorldId};

pub use data::GeodeData;
pub use events::CaveEvent;
pub use refusal::Refusal;

use crate::events::{EntityId, SessionId};

/// The wire's world type of a cave, Discovery.
pub const WORLD_TYPE: i64 = crate::stats::DISCOVERY_WORLD_TYPE;

/// What a cave world keeps while it runs.
#[derive(Debug)]
pub struct Cave {
    /// Its cave, `a`, `b` or `c`, from its name `geode_cave_<x>-<n>` ([`Cave::letter_of`]).
    pub letter: char,
    /// The seed its ground grew from.
    pub seed: u64,
    /// When it was made.
    pub created: Instant,
    pub ground: Arc<ground::CaveGround>,
    /// Its coin cells, spawner sites, turret cells and rooms.
    pub sites: ground::CaveSites,
    /// The tier of each place.
    pub tiers: tiers::CaveTiers,
    /// Its coins and their reveal entries.
    pub coins: coins::CoinState,
    /// Its wall turrets' clocks.
    pub turrets: turrets::Turrets,
    /// Its blastflowers' fuses.
    pub flowers: flowers::Flowers,
    pub spawners: spawners::Spawners,
    /// Its Thumper totems.
    pub totems: reveal::Totems,
    /// Each player's suit loadout.
    pub loadout: loadout::Loadouts,
    /// The module tools' answers on the cave's clock and their harvests.
    pub tools: tools::Tools,
    /// The world each account left last, for a return.
    pub left_last: HashMap<AccountId, WorldId>,
    /// Which entity each player was first sent, for `hooks::first_sent`.
    pub(crate) sent: BTreeSet<(EntityId, SessionId)>,
    /// What happened, for the guild and the metrics, each with its player.
    events: Vec<(SessionId, CaveEvent)>,
    /// The hooks that ran in it ([`Cave::hooks_called`]).
    pub(crate) hooks: BTreeSet<&'static str>,
}

impl Cave {
    /// A cave `letter` of `seed` made at `created`, standing on `ground` with its `sites` and
    /// `tiers` ([`ground::CaveGround::build`]).
    #[must_use]
    pub fn new(
        letter: char,
        seed: u64,
        created: Instant,
        ground: Arc<ground::CaveGround>,
        sites: ground::CaveSites,
        tiers: tiers::CaveTiers,
    ) -> Self {
        Self {
            letter,
            seed,
            created,
            ground,
            sites,
            tiers,
            coins: coins::CoinState::default(),
            turrets: turrets::Turrets::default(),
            flowers: flowers::Flowers::default(),
            spawners: spawners::Spawners::default(),
            totems: reveal::Totems::default(),
            loadout: loadout::Loadouts::default(),
            tools: tools::Tools::default(),
            left_last: HashMap::new(),
            sent: BTreeSet::new(),
            events: Vec::new(),
            hooks: BTreeSet::new(),
        }
    }

    /// The cave letter of a cave world's name `geode_cave_<x>-<n>`, `None` for
    /// another name.
    #[must_use]
    pub fn letter_of(name: &str) -> Option<char> {
        let rest = name.strip_prefix("geode_cave_")?;
        let mut chars = rest.chars();
        let letter = chars.next().filter(char::is_ascii_lowercase)?;
        let number = chars.as_str().strip_prefix('-')?;
        (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(letter)
    }

    /// Notes `event` of `session`'s player for the outbox.
    pub fn tell(&mut self, session: SessionId, event: CaveEvent) {
        self.events.push((session, event));
    }

    /// The hooks that ran in it so far, by name (`on_join`, `on_move`, ...): what a test or an
    /// admin's look reads.
    #[must_use]
    pub fn hooks_called(&self) -> &BTreeSet<&'static str> {
        &self.hooks
    }

    /// What happened that no one took yet, in order.
    #[must_use]
    pub fn events(&self) -> &[(SessionId, CaveEvent)] {
        &self.events
    }

    /// What happened since the last call, in order.
    pub fn take_events(&mut self) -> Vec<(SessionId, CaveEvent)> {
        std::mem::take(&mut self.events)
    }
}
