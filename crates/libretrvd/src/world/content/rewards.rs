//! data/rewards.yaml: the numbers of the rewards of play the install lacks.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use libretrv_world::dungeon_runs::ChestRole;
use libretrv_world::worlds::Biome;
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
    /// What the Star Bar's last fill pays.
    pub star_bar: StarBarRow,
    /// The Claims window's.
    pub claims: ClaimsRow,
    /// The redeem codes' and the referrals'.
    pub codes: CodesRow,
    /// What Paragon levels pay besides their claims.
    pub paragon: ParagonRow,
    /// What a five-star dungeon's run pays, by the biome it stands in.
    pub five_star: BTreeMap<Biome, FiveStarRow>,
}

/// The claims a five-star dungeon's run pays its players in one biome (`crate::world::host`'s
/// `five_star`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FiveStarRow {
    /// The claim of each completion.
    pub cleared: String,
    /// The claim of each boss wave, by its wave (from 1).
    pub boss_waves: BTreeMap<u32, String>,
    /// Its source.
    pub src: String,
}

/// What Paragon levels pay besides their class's claims (`crate::world::host::paragon`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParagonRow {
    /// The Paragon levels after which a class's rewards come round again.
    pub rollover: u32,
    /// Prime Time's.
    pub prime_time: PrimeTimeRow,
    /// Its source.
    pub src: String,
}

/// Prime Time's chance at a loop of the active class on each Paragon level.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrimeTimeRow {
    /// The rolls' tag (data/lootboxes.yaml `rolls`).
    pub rolls: String,
    /// The rolls' tag in a world of zone level `zone` or above.
    pub long_shade: String,
    /// That zone level.
    pub zone: u8,
    /// Its source.
    pub src: String,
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

/// What the day's last Star Bar fill pays (`crate::world::host`'s `star_bar`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarBarRow {
    /// Its credits, before a Patron's and the Double Star Bar week's multipliers; 0 pays the
    /// install's last tier claim.
    pub last_fill_credits: u32,
    /// A Patron's last fill pays `last_fill_credits` this many times.
    pub patron_times: u32,
    /// Its source.
    pub src: String,
}

impl StarBarRow {
    /// The credits the last fill pays a `patron`, in a Double Star Bar week when `doubled`; `None`
    /// when it pays the install's claim.
    #[must_use]
    pub fn last_fill(&self, patron: bool, doubled: bool) -> Option<u32> {
        let patron = if patron { self.patron_times.max(1) } else { 1 };
        let doubled = if doubled { 2 } else { 1 };
        let credits = self
            .last_fill_credits
            .saturating_mul(patron.saturating_mul(doubled));
        (credits > 0).then_some(credits)
    }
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

/// The redeem codes' pace and the referrals' level (`crate::world::host`'s `claims` and
/// `badges`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodesRow {
    /// The milliseconds a player waits between two `/redeem`s.
    pub redeem_every_ms: u64,
    /// The TRV mastery level at which an invited player counts for its inviter.
    pub referral_mastery: u32,
    /// Its source.
    pub src: String,
}

impl FiveStarRow {
    /// The claim a run pays: its completion's without a `wave`, else the claim of the boss wave
    /// `wave`, `None` for a wave without a boss.
    #[must_use]
    pub fn claim(&self, wave: Option<u32>) -> Option<&str> {
        match wave {
            None => Some(&self.cleared),
            Some(wave) => self.boss_waves.get(&wave).map(String::as_str),
        }
    }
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
        if data.paragon.rollover == 0 {
            return Err("the Paragon rollover is 0".to_owned());
        }
        let mut groups = data.chests.values().filter_map(|row| row.group.as_ref());
        match groups.find(|group| !data.caps.contains_key(*group)) {
            Some(group) => Err(format!("the group {group} has no cap")),
            None => Ok(data),
        }
    }
}
