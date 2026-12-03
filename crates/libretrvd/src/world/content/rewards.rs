//! data/rewards.yaml: the numbers of the rewards of play the install lacks.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use libretrv_world::dungeon_runs::ChestRole;
use serde::Deserialize;

const REWARDS_YAML: &str = include_str!("../../../../../data/rewards.yaml");

/// data/rewards.yaml (the file's comments say what each row does).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RewardsData {
    /// What a quest chest gives, by the row that placed it.
    pub chests: BTreeMap<ChestRole, ChestRow>,
    /// What a group's chests give a player in a game day at most, by group.
    pub caps: BTreeMap<String, CapRow>,
    /// The Claims window's.
    pub claims: ClaimsRow,
}

/// What a quest chest gives.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChestRow {
    /// Its Star Bar stars.
    pub stars: u32,
    /// Its tome charge.
    pub charge: u32,
    /// The group of [`RewardsData::caps`] whose cap it counts against; none for no cap.
    #[serde(default)]
    pub group: Option<String>,
    /// Its source.
    pub src: String,
}

/// A group's daily cap.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapRow {
    /// The stars.
    pub stars: u32,
    /// The stars each chest gives once the day's `stars` are given.
    #[serde(default)]
    pub after: u32,
    /// The tome charge.
    pub charge: u32,
    /// Its source.
    pub src: String,
}

/// The Claims window's limits.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimsRow {
    /// The claims a CLAIM ALL takes at most.
    pub claim_all: usize,
    /// The milliseconds a session waits between two.
    pub claim_all_every_ms: u64,
    /// The milliseconds a session waits between two CLAIMs.
    pub claim_every_ms: u64,
    /// Its source.
    pub src: String,
}

impl RewardsData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// If the built-in file does not parse; the claims' tests read it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<RewardsData> =
            LazyLock::new(|| RewardsData::parse(REWARDS_YAML).expect("built-in rewards data"));
        &BUILTIN
    }

    /// The rewards of `text`; an unknown role, a negative number, or a group without a cap
    /// refuses it.
    ///
    /// # Errors
    ///
    /// What is wrong, in words.
    pub fn parse(text: &str) -> Result<Self, String> {
        let data: Self = serde_norway::from_str(text).map_err(|error| error.to_string())?;
        let mut groups = data.chests.values().filter_map(|row| row.group.as_ref());
        match groups.find(|group| !data.caps.contains_key(*group)) {
            Some(group) => Err(format!("the group {group} has no cap")),
            None => Ok(data),
        }
    }
}
