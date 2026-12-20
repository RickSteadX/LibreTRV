//! Writes what a run puts in its players' records.

use std::sync::LazyLock;
use std::time::Instant;

use serde::Deserialize;

use super::events::{DelveEvent, Part};
use super::later::What;
use super::path;
use super::service::TierRecord;
use crate::DelveKind;
use crate::events::{Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;

const RECORDS_YAML: &str = include_str!("../../../../data/delves/records.yaml");

/// The f3 phase of a tier its timer stopped, or its depth cap.
const STOPPED: &str = "interphasepostbossstopped";

/// What a player's host is sent.
#[derive(Debug, Clone, PartialEq)]
pub enum RecordsPart {
    /// A tier ended at its boss's death.
    Tier(TierEnd),
    /// The heavy chest made the week's vault entries of a delve of `kind`, its boss frame at Unix
    /// ms `at_ms` (0x272 f2).
    Vault {
        /// The delve's kind: a private one makes two entries, a public one one (captured f1).
        kind: DelveKind,
        /// f2 of each.
        at_ms: i64,
    },
    /// The player's key opened the vault: the entries of its latest index are opened (f2 f3).
    Opened,
    /// A tier's part moved the player's rating (`super::dpd`): its pair now, kept as the one
    /// a delve of `kind` rates it on.
    Rated {
        /// The delve's kind.
        kind: DelveKind,
        pair: super::rating::Pair,
    },
}

/// A tier's end as its players' records take it.
#[derive(Debug, Clone, PartialEq)]
pub struct TierEnd {
    /// The delve's kind.
    pub kind: DelveKind,
    /// The tier's depth.
    pub depth: u32,
    /// Its time, f32((T.f3 - T.f0)/1000) seconds.
    pub seconds: f32,
    /// T.f3, the boss-death frame's Unix ms.
    pub at_ms: i64,
    /// Whether it counts as cleared: not stopped by its timer (a continue tier, or the depth cap's
    /// stopped one).
    pub cleared: bool,
    /// On a vault tier, the seconds from the start of the run's three tiers to this kill,
    /// f32((T(n).f3 - T(n - 2).f0)/1000) (635.435, 509.842, 605.312).
    pub three: Option<f32>,
}

/// A records step, due at once ([`What::Records`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordsStep {
    /// Tier `n`'s boss died.
    Tier(u32),
    /// Tier `n`'s heavy chest made the vault entries.
    Vault(u32),
    /// The session's key opened the vault.
    Opened(SessionId),
}

/// data/delves/records.yaml.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordsData {
    pub src: String,
    pub boards: BoardsData,
    pub karma: KarmaData,
    pub r272: R272Data,
}

/// records.yaml `boards`: the DelveDepth board of each kind.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardsData {
    pub public: i64,
    pub private: i64,
    pub challenge: i64,
}

/// records.yaml `karma`: the 0x2A4 entries a boss death counts.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KarmaData {
    pub minor: String,
    pub major: String,
}

/// records.yaml `r272`: the own 0x272's keys and the vault entries' kinds.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct R272Data {
    pub depth: ByMode,
    pub three: ByMode,
    pub class_stride: i64,
    pub vault_kinds: VaultKinds,
}

/// A key per kind with records (a Challenge delve's are unknown: none).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ByMode {
    pub public: u64,
    pub private: u64,
}

/// records.yaml `r272.vault_kinds`: the f1 of the entries the heavy chest makes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultKinds {
    pub public: Vec<i64>,
    pub private: Vec<i64>,
}

impl RecordsData {
    /// The built-in data/delves/records.yaml.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<RecordsData> = LazyLock::new(|| {
            serde_norway::from_str(RECORDS_YAML).expect("data/delves/records.yaml")
        });
        &BUILTIN
    }

    /// The DelveDepth board of `kind`.
    #[must_use]
    pub const fn board(&self, kind: DelveKind) -> i64 {
        match kind {
            DelveKind::Public => self.boards.public,
            DelveKind::Private => self.boards.private,
            DelveKind::Challenge => self.boards.challenge,
        }
    }
}

impl ByMode {
    /// The key of `kind`; `None` for a Challenge delve.
    #[must_use]
    pub const fn of(&self, kind: DelveKind) -> Option<u64> {
        match kind {
            DelveKind::Public => Some(self.public),
            DelveKind::Private => Some(self.private),
            DelveKind::Challenge => None,
        }
    }
}

impl VaultKinds {
    /// The f1 of the entries a delve of `kind` makes.
    #[must_use]
    pub fn of(&self, kind: DelveKind) -> &[i64] {
        match kind {
            DelveKind::Public | DelveKind::Challenge => &self.public,
            DelveKind::Private => &self.private,
        }
    }
}

/// Tier `n`'s boss died at `now` (`hooks::on_boss_death`): its end is sent at once, after the
/// death's own changes.
pub fn boss_died(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    if let Some(delve) = instance.delve.as_mut() {
        delve
            .later_mut()
            .push(now, What::Records(RecordsStep::Tier(n)));
    }
    Vec::new()
}

/// Tier `n`'s heavy chest made its players a vault entry of the week at `now` (0x272 f2), sent
/// at once; the loot module calls it.
pub fn vault_entry(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    if let Some(delve) = instance.delve.as_mut() {
        delve
            .later_mut()
            .push(now, What::Records(RecordsStep::Vault(n)));
    }
    Vec::new()
}

/// `session`'s key opened the vault at `now`: its entries of the week's latest index opened
/// (0x272 f2 f3), sent at once; the loot module calls it.
pub fn vault_opened(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    if let Some(delve) = instance.delve.as_mut() {
        delve
            .later_mut()
            .push(now, What::Records(RecordsStep::Opened(session)));
    }
    Vec::new()
}

/// A due records step (`hooks::step`).
pub(crate) fn step(instance: &mut Instance, step: RecordsStep, now: Instant) -> Vec<Outgoing> {
    let part = match step {
        RecordsStep::Tier(n) => tier_end(instance, n, now).map(RecordsPart::Tier),
        RecordsStep::Vault(n) => instance.delve.as_ref().map(|delve| RecordsPart::Vault {
            kind: delve.order().mode,
            at_ms: ended_ms(record(delve, n), delve, now),
        }),
        RecordsStep::Opened(session) => {
            return tell(instance, Some(session), &RecordsPart::Opened);
        }
    };
    part.map_or_else(Vec::new, |part| tell(instance, None, &part))
}

/// Tier `n`'s end as its record holds it at `now`; `None` outside a delve.
fn tier_end(instance: &mut Instance, n: u32, now: Instant) -> Option<TierEnd> {
    let (depth, vault) = super::plan::plan_of(instance, n).map(|plan| (plan.depth, plan.vault))?;
    let delve = instance.delve.as_ref()?;
    let state = delve.service().state();
    let tier = record(delve, n);
    let at_ms = ended_ms(tier, delve, now);
    let since = |from: Option<&TierRecord>| {
        let from = from.map_or(at_ms, |from| from.path_start_ms);
        // The f32 of the client's seconds (7 of 9 bit-exact).
        ((at_ms - from) as f64 / 1000.0) as f32
    };
    let stopped = (state.requirement.as_ref()).is_some_and(|tree| tree.key == STOPPED);
    // The depth cap's tier (`DelveOrder::bounds`: tiers 0 to f28.f7) stops cleared.
    let capped = n >= delve.order().cap;
    let three = n
        .checked_sub(2)
        .filter(|_| vault)
        .map(|first| since(record(delve, first)));
    Some(TierEnd {
        kind: delve.order().mode,
        depth,
        seconds: since(tier),
        at_ms,
        cleared: !stopped || capped,
        three,
    })
}

/// Tier `n`'s record in 0x3AC f1: the one whose f4 is `n`, else the `n`th.
fn record(delve: &super::Delve, n: u32) -> Option<&TierRecord> {
    let tiers = &delve.service().state().tiers;
    let by_id = tiers.iter().find(|tier| tier.tier == i64::from(n));
    by_id.or_else(|| tiers.get(usize::try_from(n).ok()?))
}

/// When `tier`'s boss died, T.f3; Unix ms `now` before the lair wrote it.
fn ended_ms(tier: Option<&TierRecord>, delve: &super::Delve, now: Instant) -> i64 {
    (tier.map(|tier| tier.boss_end_ms))
        .filter(|&ms| ms > 0)
        .unwrap_or_else(|| path::unix_ms(delve, now))
}

/// `part` to `only`, or to every player of the world, each in an own update of its entity.
fn tell(instance: &Instance, only: Option<SessionId>, part: &RecordsPart) -> Vec<Outgoing> {
    let players = instance.sim.players.iter();
    let players = players.filter(|(session, _)| only.is_none_or(|only| **session == only));
    players
        .map(|(&session, player)| {
            let parts = vec![Part::Records(part.clone())];
            let update = DelveEvent::OwnUpdate {
                player: player.entity,
                parts,
            };
            Outgoing::new(session, WorldEvent::Delve(update))
        })
        .collect()
}
