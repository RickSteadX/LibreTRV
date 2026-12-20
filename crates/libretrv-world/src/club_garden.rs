//! Gardening in a club's world (`crate::garden` covers a cornerstone's).

use std::collections::{BTreeMap, BTreeSet};

use libretrv_store::AccountId;
use serde::{Deserialize, Serialize};

use crate::clubs::LogEntry;
use crate::events::EntityId;
use crate::garden::Tending;
use crate::geom::BlockPos;

/// A planted cell of a club's world.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClubPlant {
    /// The account that planted it.
    pub planter: i64,
    /// The seed planted there, shown as a sprout.
    pub seed: String,
    /// When it was planted, Unix ms.
    pub planted: i64,
    /// What it grew into; `None` while a sprout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grown: Option<String>,
    /// A garden plant's upkeep, its cell's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tending: Option<Tending>,
    /// For a plant that is not shared, each player's record of it (its 0x3A0), by account.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub records: BTreeMap<i64, Tending>,
}

/// What a club's garden did that its host tells beyond its world events: the club log's
/// entries (their time the host's), whether the gardening service's lists changed, and whose
/// records changed.
#[derive(Debug, Default)]
pub struct GardenNews {
    /// Entries for the club's log.
    pub logs: Vec<LogEntry>,
    /// Whether the garden plants listed changed.
    pub listed: bool,
    /// The players whose records changed.
    pub records: BTreeSet<AccountId>,
}

impl GardenNews {
    /// Whether there is nothing to tell.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.logs.is_empty() && !self.listed && self.records.is_empty()
    }
}

/// The world's `gardeningservice` lists ([`crate::Instance::club_garden_listing`]): the cap, then
/// the shared and the other garden plants, each its upkeep entity and its chunk (x and z by 16).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GardenListing {
    /// The most planted cells.
    pub cap: usize,
    /// The shared garden plants (f5).
    pub shared: Vec<(EntityId, [i32; 2])>,
    /// The others (f4).
    pub own: Vec<(EntityId, [i32; 2])>,
}

/// A club's world's garden.
#[derive(Debug, Default)]
pub(crate) struct ClubGarden {
    /// Its planted cells.
    pub(crate) plants: BTreeMap<BlockPos, ClubPlant>,
    /// The upkeep entities its garden plants are shown with.
    pub(crate) upkeep: BTreeMap<BlockPos, EntityId>,
    /// When it is next due a growth, Unix ms.
    pub(crate) due: i64,
    pub(crate) unsaved: bool,
    pub(crate) news: GardenNews,
}

impl ClubGarden {
    /// The cell whose upkeep entity is `entity`.
    pub(crate) fn cell_of(&self, entity: EntityId) -> Option<BlockPos> {
        (self.upkeep.iter()).find_map(|(&pos, &shown)| (shown == entity).then_some(pos))
    }

    /// Marks it changed: saved at the next flush, swept at the next sweep.
    pub(crate) fn touched(&mut self) {
        self.unsaved = true;
        self.due = i64::MIN;
    }
}
