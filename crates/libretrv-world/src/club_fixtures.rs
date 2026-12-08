//! Club fixtures: what a club buys, places, upgrades and rents, its Clubit vault and the members'
//! donations, the Clubit Stand, and the buffs a club's active fixtures give the members whose
//! primary club it is (research: target/agents/notes/clubs2/research2.md sections 1.3 to 1.6, and
//! research3.md, which wins where they differ). The table is data/club_fixtures.yaml.
//!
//! | Rule | Source |
//! |---|---|
//! | A purchase, an upgrade and the rent are paid from the club's vault (the record's f23) | WIKI ("the club either doesn't have enough clubits"), FACT `clubitsBalance` |
//! | Placing (`StartPlacement`, permission 18) pays the first rent; upgrading (`LevelUp`, 19) pays the next tier's cost and no rent | FACT exe permissions, WIKI rents |
//! | A rent runs to the next Monday 11:00 UTC: `PayUpkeep` (19) and the club's auto-pay (f27) set the fixture's 0x332 f3 and f24 f1 there | OBSERVED (paid-until, the Monday 11:17 auto-pay) |
//! | Rent is `floor(rent × multiplier)`, the multiplier the product of the placed generators' factors for the fixture's type, shown as f24 f3 | FACT inst `UpkeepMod`, OBSERVED 8 of 8 amounts; the product of two generators ours |
//! | A fixture of rent 0 is active while placed (the window's pay button needs a due of 1 or more, FACT `FUN_140173a50`) | ours |
//! | Auto-pay pays each placed fixture whose period ended, in place order, while the vault holds its rent | OBSERVED; the order and a short vault's skip ours (partial payment UNKNOWN) |
//! | The vault's cap is the Trovian Clubit Union's tier's: 3,000, 9,000, none | FACT, OBSERVED |
//! | A donation adds to the vault and the member's f14, a member above Initiate's alone ([`donates`]) | OBSERVED (f14 nonzero for 83 of C's members), log 36; ours who donates |
//! | The Clubit Stand pays its market tier's 100/200/300 into the vault once a game day per club, needing the market active and permission 17 | FACT inst, OBSERVED 300 and log 39, INFERRED once a day |
//! | The buffs reach members whose primary club it is, outside world types 10, 12 and 17 | FACT text and `effects/club_dmg_autoremove` |
//! | A fixture's effects beyond stats go on those members as worn effects ([`effects_of`], [`crate::abilities::FIXTURE_WORN`]): the flask's tier's consume listener, `abilities/fixture/flask_effect_N`, a charge back on 1, 2 or 3 % of drinks | FACT inst (0x1E0, its 0x20C fuel +1); the members and worlds the buffs' (INFERRED) |
//! | The refusal codes 0 to 12 in `$ClubUI_FixtureFailure_*`'s order | FACT names, INFERRED numbers (6, 8 and 9 agree with research2) |
//!
//! Every write is a [`libretrv_store::FixtureChange`] in a [`ClubChange::Fixture`], money as a
//! change ([`libretrv_store::club_fixtures`]), so the store refuses a payment the vault no longer
//! holds whoever judged first.
//!
//! Each request's club log entries (types 28 to 31, 36 and 39, part D's log API) ride in its plan's
//! [`FixturePlan::log`], which the world host posts to the club service once the plan is stored;
//! the auto-pay's (31, actor 0) are its own changes ([`crate::clubs::Book::log_change`]). The
//! club's level is part D's, the record's f16 ([`club_level`]).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use libretrv_content::tables::Modifier;
use libretrv_store::{
    AccountId, ClubChange, ClubFixtureRows, ClubId, FixtureChange, FixturePlace, FixtureRow,
};
use serde::Deserialize;

use crate::clubs::{Book, Club, LogEntry, LogKind, Permission};

const CLUB_FIXTURES_YAML: &str = include_str!("../../../data/club_fixtures.yaml");

/// A day in milliseconds.
const DAY_MS: i64 = 86_400_000;

/// `KFixtureType` (FACT, the exe's enum).
pub mod kind {
    /// The Union and the Rally of Heroes.
    pub const BASE: u8 = 0;
    /// The combat fixtures.
    pub const COMBAT: u8 = 1;
    /// The utility fixtures.
    pub const UTILITY: u8 = 2;
    /// The Effigies.
    pub const ULTIMATE: u8 = 3;
    /// The event place.
    pub const EVENT: u8 = 4;
    /// How many there are.
    pub const COUNT: usize = 5;
}

/// The currency of every fixture price, and what a donation gives (FACT, every 0x332 tier's f1;
/// 0x33E f0).
pub const CLUBIT: &str = "item/currency/clubit";

/// The fixture table and its rules (data/club_fixtures.yaml).
#[derive(Debug)]
pub struct FixtureData {
    /// Per `KFixtureType`, the `club/levels` row that opens each of its places.
    pub places: [Vec<u32>; kind::COUNT],
    /// The fixtures every club owns from its start, in slots from 0.
    pub starting: Vec<String>,
    /// The vault's cap by the Union's tier; `None` for none.
    pub vault_caps: [Option<i64>; 3],
    /// What the Clubit Stand pays by the market's tier.
    pub stand: [i64; 3],
    /// The fixtures.
    pub fixtures: Vec<FixtureDef>,
}

/// A fixture (data/club_fixtures.yaml).
#[derive(Debug)]
pub struct FixtureDef {
    /// Its prefab, `placeable/fixture/<name>`.
    pub prefab: String,
    /// Its `KFixtureType`.
    pub kind: u8,
    /// Its 0x332 f0, the `club/levels` row it needs.
    pub level: u32,
    /// Each tier's Clubit cost.
    pub costs: [i64; 3],
    /// Each tier's weekly rent.
    pub rents: [i64; 3],
    /// Its blueprints' stem.
    pub blueprint: String,
    /// Whether the fixture merchants sell it.
    pub sold: bool,
    /// Each tier's buffs; empty for none.
    pub stats: Vec<Vec<Modifier>>,
    /// Each tier's effect beyond its stats, worn by the members (module docs); empty for none.
    pub effects: Vec<String>,
    /// A generator's rent factors: the types it serves, and its factor by tier.
    pub upkeep: Option<(Vec<u8>, [f32; 3])>,
}

impl FixtureDef {
    /// Its blueprint at `tier`, as `Blueprints::load` names it: `<stem>_0N`, N the tier from 1.
    #[must_use]
    pub fn blueprint(&self, tier: u8) -> String {
        format!("{}_0{}", self.blueprint, tier + 1)
    }

    /// Its blueprint's file at `tier`, as 0x334's f3 holds it (OBSERVED).
    #[must_use]
    pub fn blueprint_file(&self, tier: u8) -> String {
        format!("{}.blueprint", self.blueprint(tier))
    }

    /// Its name, the prefab's last part (`armor`).
    #[must_use]
    pub fn name(&self) -> &str {
        self.prefab.rsplit('/').next().unwrap_or(&self.prefab)
    }

    /// Its name key, which log 31's f7 holds (OBSERVED form `$prefabs_<path>_name`).
    #[must_use]
    pub fn name_key(&self) -> String {
        format!("$prefabs_{}_name", self.prefab.replace('/', "_"))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    places: Vec<Vec<u32>>,
    starting: Vec<String>,
    vault_caps: [i64; 3],
    stand: [i64; 3],
    fixtures: Vec<FileFixture>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileFixture {
    prefab: String,
    kind: u8,
    level: u32,
    costs: [i64; 3],
    rents: [i64; 3],
    blueprint: String,
    #[serde(default = "sold")]
    sold: bool,
    #[serde(default)]
    stats: Vec<Vec<FileModifier>>,
    #[serde(default)]
    effects: Vec<String>,
    #[serde(default)]
    upkeep: Option<FileUpkeep>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileUpkeep {
    types: Vec<u8>,
    factors: [f32; 3],
}

/// A stat row of a tier: stat, operation, amount, label and flags (0x110 f4's).
type FileModifier = (i64, i64, f32, String, i64);

fn sold() -> bool {
    true
}

impl FixtureData {
    /// Reads data/club_fixtures.yaml's `text`.
    ///
    /// # Errors
    ///
    /// The fault: a text that does not parse, not five place lists, a kind past 4, or a tier's
    /// stats or effects past three.
    pub fn parse(text: &str) -> Result<Self, String> {
        let file: File = serde_norway::from_str(text).map_err(|e| e.to_string())?;
        let places: [Vec<u32>; kind::COUNT] = (file.places.try_into())
            .map_err(|_| "places: one list per KFixtureType, five".to_owned())?;
        let fixtures = (file.fixtures.into_iter())
            .map(|fixture| {
                if usize::from(fixture.kind) >= kind::COUNT
                    || fixture.stats.len() > 3
                    || fixture.effects.len() > 3
                {
                    return Err(format!(
                        "{}: a kind past 4, or stats or effects past T3",
                        fixture.prefab
                    ));
                }
                let stats = (fixture.stats.into_iter())
                    .map(|tier| tier.into_iter().map(modifier).collect())
                    .collect();
                Ok(FixtureDef {
                    prefab: fixture.prefab,
                    kind: fixture.kind,
                    level: fixture.level,
                    costs: fixture.costs,
                    rents: fixture.rents,
                    blueprint: fixture.blueprint,
                    sold: fixture.sold,
                    stats,
                    effects: fixture.effects,
                    upkeep: fixture.upkeep.map(|upkeep| (upkeep.types, upkeep.factors)),
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            places,
            starting: file.starting,
            vault_caps: file.vault_caps.map(|cap| (cap >= 0).then_some(cap)),
            stand: file.stand,
            fixtures,
        })
    }

    /// The fixture of `prefab` (ASCII case ignored).
    #[must_use]
    pub fn get(&self, prefab: &str) -> Option<&FixtureDef> {
        (self.fixtures.iter()).find(|def| def.prefab.eq_ignore_ascii_case(prefab))
    }

    /// Every tier's effect of every fixture ([`FixtureDef::effects`]), for the content to read.
    pub fn effect_paths(&self) -> impl Iterator<Item = &str> {
        (self.fixtures.iter()).flat_map(|def| def.effects.iter().map(String::as_str))
    }

    /// Whether the place `index` of type `kind` is open to a club of level `level`.
    #[must_use]
    pub fn open(&self, kind: u8, index: u8, level: u32) -> bool {
        let row = self
            .places
            .get(usize::from(kind))
            .and_then(|p| p.get(usize::from(index)));
        row.is_some_and(|&row| row <= level + 1)
    }
}

fn modifier((stat, op, amount, label, flags): FileModifier) -> Modifier {
    Modifier {
        stat,
        op,
        amount,
        label,
        flags,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// The fixture table (data/club_fixtures.yaml, compiled in).
#[must_use]
pub fn data() -> &'static FixtureData {
    static DATA: LazyLock<FixtureData> = LazyLock::new(|| {
        FixtureData::parse(CLUB_FIXTURES_YAML)
            .unwrap_or_else(|fault| panic!("data/club_fixtures.yaml: {fault}"))
    });
    &DATA
}

/// The end of the rent period counting at `now` (Unix ms): the next Monday 11:00 UTC (OBSERVED).
#[must_use]
pub fn period_end(now: i64) -> i64 {
    crate::crafting::next_reset(2, now).unwrap_or(now)
}

/// The fixture service's period start (0x334 f3) at `now`: the last 11:00 UTC (OBSERVED once, a
/// Saturday's 11:00 on that Saturday; INFERRED the daily reset).
#[must_use]
pub fn period_start(now: i64) -> i64 {
    crate::crafting::next_reset(1, now).unwrap_or(now) - DAY_MS
}

/// The game day counting at `now`, days since the 1970-01-01 11:00 UTC reset.
#[must_use]
pub fn game_day(now: i64) -> i64 {
    period_start(now).div_euclid(DAY_MS)
}

/// A fixture a club owns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owned {
    /// Its prefab.
    pub prefab: String,
    /// Its tier, 0 to 2.
    pub tier: u8,
    /// The end of the last period paid, Unix ms; 0 for never.
    pub paid_until: i64,
    /// Where it stands.
    pub place: Option<FixturePlace>,
}

/// A club's fixtures, vault and donations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fixtures {
    /// The Clubits in the vault (f23).
    pub clubits: i64,
    /// The game day the stand last paid; −1 for never.
    pub stand_day: i64,
    /// The fixtures it owns, by their 0x330 slot.
    pub owned: BTreeMap<u32, Owned>,
    /// Each member's Clubits donated (member f14).
    pub donations: BTreeMap<AccountId, i64>,
}

impl Fixtures {
    /// The fixtures of stored `rows`: the starting fixtures in their slots at T1, unpaid and
    /// unplaced, where no row holds them, then the rows.
    #[must_use]
    pub fn from_rows(rows: ClubFixtureRows) -> Self {
        let mut owned = BTreeMap::new();
        for (slot, prefab) in (0..).zip(&data().starting) {
            let fresh = Owned {
                prefab: prefab.clone(),
                tier: 0,
                paid_until: 0,
                place: None,
            };
            owned.insert(slot, fresh);
        }
        for row in rows.fixtures {
            owned.retain(|_, held: &mut Owned| !held.prefab.eq_ignore_ascii_case(&row.prefab));
            owned.insert(row.slot, owned_of(row));
        }
        Self {
            clubits: rows.clubits,
            stand_day: rows.stand_day,
            owned,
            donations: rows.donations.into_iter().collect(),
        }
    }

    /// Takes a stored `change` in ([`libretrv_store::club_fixtures`]).
    pub fn apply(&mut self, change: &FixtureChange) {
        match change {
            FixtureChange::Clubits { delta, .. } => self.clubits += delta,
            FixtureChange::Fixture(row) => {
                let paid = self.owned.get(&row.slot).map_or(0, |held| held.paid_until);
                let owned = owned_of(row.clone());
                let paid_until = owned.paid_until.max(paid);
                self.owned.insert(
                    row.slot,
                    Owned {
                        paid_until,
                        ..owned
                    },
                );
            }
            FixtureChange::Paid { slot, until, .. } => {
                if let Some(owned) = self.owned.get_mut(slot) {
                    owned.paid_until = owned.paid_until.max(*until);
                }
            }
            FixtureChange::Donated {
                account, clubits, ..
            } => *self.donations.entry(*account).or_default() += clubits,
            FixtureChange::StandPaid { day, .. } => self.stand_day = *day,
        }
    }

    /// The slot and fixture of `prefab`, if the club owns it.
    #[must_use]
    pub fn owned_of(&self, prefab: &str) -> Option<(u32, &Owned)> {
        (self.owned.iter())
            .find(|(_, owned)| owned.prefab.eq_ignore_ascii_case(prefab))
            .map(|(slot, owned)| (*slot, owned))
    }

    /// The slot and fixture standing at the place `index` of type `kind`.
    #[must_use]
    pub fn at_place(&self, kind: u8, index: u8) -> Option<(u32, &Owned)> {
        (self.owned.iter())
            .find(|(_, owned)| {
                owned
                    .place
                    .is_some_and(|p| p.kind == kind && p.index == index)
            })
            .map(|(slot, owned)| (*slot, owned))
    }

    /// The vault's cap: the Union's tier's ([`FixtureData::vault_caps`]).
    #[must_use]
    pub fn cap(&self) -> Option<i64> {
        let tier = self
            .owned_of("placeable/fixture/vault")
            .map_or(0, |(_, u)| u.tier);
        data().vault_caps[usize::from(tier.min(2))]
    }

    /// The rent multiplier of a fixture of `kind`: the product of the placed generators' factors
    /// that serve it (module docs).
    #[must_use]
    pub fn multiplier(&self, kind: u8) -> f32 {
        let placed = self.owned.values().filter(|owned| owned.place.is_some());
        placed
            .filter_map(|owned| {
                let (types, factors) = data().get(&owned.prefab)?.upkeep.as_ref()?;
                types
                    .contains(&kind)
                    .then(|| factors[usize::from(owned.tier.min(2))])
            })
            .product()
    }

    /// What `owned`'s period costs: its tier's rent × its type's multiplier, rounded down.
    #[must_use]
    pub fn rent(&self, owned: &Owned) -> i64 {
        let Some(def) = data().get(&owned.prefab) else {
            return 0;
        };
        let rent = def.rents[usize::from(owned.tier.min(2))] as f32 * self.multiplier(def.kind);
        rent.floor() as i64
    }

    /// Whether `owned` stands active at `now`: placed, and paid past `now` or of rent 0.
    #[must_use]
    pub fn active(&self, owned: &Owned, now: i64) -> bool {
        owned.place.is_some() && (owned.paid_until > now || self.rent(owned) == 0)
    }

    /// The paid-until time the client is shown for `owned` at `now` (0x332 f3, f24 f1): a placed
    /// fixture of rent 0 the period's end, else its own.
    #[must_use]
    pub fn shown_until(&self, owned: &Owned, now: i64) -> i64 {
        if owned.place.is_some() && self.rent(owned) == 0 {
            period_end(now)
        } else {
            owned.paid_until
        }
    }

    /// The first slot no fixture holds.
    #[must_use]
    pub fn free_slot(&self) -> u32 {
        (0..)
            .find(|slot| !self.owned.contains_key(slot))
            .unwrap_or(0)
    }

    /// The buffs the active fixtures give at `now`, in slot order (module docs).
    #[must_use]
    pub fn buffs(&self, now: i64) -> Vec<Modifier> {
        (self.owned.values())
            .filter(|owned| self.active(owned, now))
            .filter_map(|owned| {
                data()
                    .get(&owned.prefab)?
                    .stats
                    .get(usize::from(owned.tier))
            })
            .flatten()
            .cloned()
            .collect()
    }

    /// The effects the active fixtures put on at `now`, beyond their buffs, in slot order
    /// ([`FixtureDef::effects`]).
    #[must_use]
    pub fn effects(&self, now: i64) -> Vec<String> {
        (self.owned.values())
            .filter(|owned| self.active(owned, now))
            .filter_map(|owned| {
                let def = data().get(&owned.prefab)?;
                def.effects.get(usize::from(owned.tier)).cloned()
            })
            .collect()
    }

    /// Whether the fixture `prefab` stands active at `now` (the `fixtureactive` requirement).
    #[must_use]
    pub fn is_active(&self, prefab: &str, now: i64) -> bool {
        self.owned_of(prefab)
            .is_some_and(|(_, owned)| self.active(owned, now))
    }
}

fn owned_of(row: FixtureRow) -> Owned {
    Owned {
        prefab: row.prefab,
        tier: row.tier,
        paid_until: row.paid_until,
        place: row.place,
    }
}

/// The world types the buffs never reach (FACT inst `effects/club_dmg_autoremove`'s refusal).
pub const NO_BUFF_WORLDS: [i64; 3] = [10, 12, 17];

/// The buffs `account`'s primary club gives it at `now` in a world of `kind`, PvP on or off
/// (module docs; ours that PvP takes them away, WIKI "outside Battle Arenas").
#[must_use]
pub fn buffs_of(
    book: &Book,
    account: AccountId,
    (kind, pvp): (libretrv_store::WorldKind, bool),
    now: i64,
) -> Vec<Modifier> {
    if pvp || NO_BUFF_WORLDS.contains(&crate::converters::world_type(kind)) {
        return Vec::new();
    }
    let primary = book
        .badge(account)
        .primary
        .and_then(|(club, _)| book.club(club));
    primary
        .map(|club| club.fixtures.buffs(now))
        .unwrap_or_default()
}

/// The effects `account`'s primary club's active fixtures put on it at `now` beyond their buffs, in
/// a world of `kind`, PvP on or off: where [`buffs_of`] gives buffs (module docs).
#[must_use]
pub fn effects_of(
    book: &Book,
    account: AccountId,
    (kind, pvp): (libretrv_store::WorldKind, bool),
    now: i64,
) -> Vec<String> {
    if pvp || NO_BUFF_WORLDS.contains(&crate::converters::world_type(kind)) {
        return Vec::new();
    }
    let primary = book.badge(account).primary;
    let club = primary.and_then(|(club, _)| book.club(club));
    club.map(|club| club.fixtures.effects(now))
        .unwrap_or_default()
}

/// The club's level as the fixtures read it: part D's, the record's f16
/// ([`crate::clubs::Club::progress`]).
#[must_use]
pub fn club_level(club: &Club) -> u32 {
    club.progress.level
}

/// Why a fixture request changes nothing: `$ClubUI_FixtureFailure_*` in its order (FACT names,
/// INFERRED numbers, module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixtureRefusal {
    /// 1: a request trvd cannot read or serve here (outside the club's world, a fixture moved).
    InternalError = 1,
    /// 2: the rank lacks the permission.
    InsufficientPrivilege = 2,
    /// 3: the vault is short, or full for a donation.
    InsufficientCurrency = 3,
    /// 4: the club's level is too low for the fixture.
    InsufficientClubLevel = 4,
    /// 5: no fixture there.
    NoFixtureInThatSlot = 5,
    /// 6: the Rally of Heroes holds heroes, so it is neither taken up nor upgraded (FACT, the
    /// exe's code 6; `Registry::rally_has_heroes`).
    HasAdventureNpc = 6,
    /// 8: paid already.
    AlreadyActive = 8,
    /// 9: at T3.
    AlreadyMaxLevel = 9,
    /// 10: a fixture of another type, or one the club owns already.
    BadFixtureType = 10,
    /// 11: the place is locked at the club's level.
    SlotLocked = 11,
    /// 12: the place holds another fixture.
    NoOpenSlot = 12,
}

impl FixtureRefusal {
    /// Its code, as `LevelUp (int)` and `Remove (int)` answer it.
    #[must_use]
    pub fn code(self) -> i64 {
        self as i64
    }

    /// Its text key.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::InternalError => "$ClubUI_FixtureFailure_InternalError",
            Self::InsufficientPrivilege => "$ClubUI_FixtureFailure_InsufficientPrivilege",
            Self::InsufficientCurrency => "$ClubUI_FixtureFailure_InsufficientCurrency",
            Self::InsufficientClubLevel => "$ClubUI_FixtureFailure_InsufficientClubLevel",
            Self::NoFixtureInThatSlot => "$ClubUI_FixtureFailure_NoFixtureInThatSlot",
            Self::HasAdventureNpc => "$ClubUI_FixtureFailure_HasAdventureNpc",
            Self::AlreadyActive => "$ClubUI_FixtureFailure_AlreadyActive",
            Self::AlreadyMaxLevel => "$ClubUI_FixtureFailure_AlreadyMaxLevel",
            Self::BadFixtureType => "$ClubUI_FixtureFailure_BadFixtureType",
            Self::SlotLocked => "$ClubUI_FixtureFailure_SlotLocked",
            Self::NoOpenSlot => "$ClubUI_FixtureFailure_NoOpenSlot",
        }
    }
}

/// A fixture request of a member standing in its club's world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// A fixture merchant's offer: the fixture at T1 into the next free slot (permission 19).
    Buy {
        /// Its prefab.
        prefab: String,
    },
    /// `StartPlacement (type, place, slot)` (permission 18), its blueprint's origin and turns the
    /// host's.
    Place {
        /// The place's type.
        kind: u8,
        /// The place.
        index: u8,
        /// The fixture's slot.
        slot: u32,
        /// The blueprint's origin.
        at: [i32; 3],
        /// Its quarter turns.
        turns: u8,
    },
    /// `Remove (type, place, …)` (permission 18).
    Remove {
        /// The place's type.
        kind: u8,
        /// The place.
        index: u8,
    },
    /// `LevelUp (slot)` (permission 19).
    LevelUp {
        /// The fixture's slot.
        slot: u32,
    },
    /// `PayUpkeep (type, place)` (permission 19).
    Pay {
        /// The place's type.
        kind: u8,
        /// The place.
        index: u8,
    },
    /// Clubits from the member's bag into the vault (any member).
    Donate {
        /// How many.
        clubits: i64,
    },
    /// The Clubit Stand's daily payout (permission 17, the market active).
    Stand,
}

/// A blueprint stamped or taken away: the fixture's, at its tier, origin and turns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// The blueprint's name (`Blueprints::load`'s).
    pub blueprint: String,
    /// Its origin.
    pub at: [i32; 3],
    /// Its quarter turns.
    pub turns: u8,
}

/// What a fixture request does: the store writes, then the blueprints the host takes away and
/// stamps, in that order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FixturePlan {
    /// The writes, each a [`ClubChange::Fixture`].
    pub changes: Vec<ClubChange>,
    /// A placed blueprint to take away.
    pub unstamp: Option<Stamp>,
    /// A blueprint to stamp.
    pub stamp: Option<Stamp>,
    /// Its club log entries, for the club service to write after the plan (part D's log API).
    pub log: Vec<LogEntry>,
}

/// Whether `account` may give Clubits to `club`'s vault: a member, above Initiate (FACT
/// `FUN_140590c70`, the client's member; ours that the vault takes a member's alone).
#[must_use]
pub fn donates(book: &Book, club: ClubId, account: AccountId) -> bool {
    book.standing(club, account)
        .is_some_and(|standing| standing.rank.is_member())
}

/// Plans `request` of `actor`'s in `club` at `now` (Unix ms; module docs).
///
/// # Errors
///
/// The [`FixtureRefusal`] the request meets first.
pub fn plan(
    book: &Book,
    club: ClubId,
    actor: AccountId,
    request: &Request,
    now: i64,
) -> Result<FixturePlan, FixtureRefusal> {
    let found = book.club(club).ok_or(FixtureRefusal::InternalError)?;
    let standing = book
        .standing(club, actor)
        .ok_or(FixtureRefusal::InsufficientPrivilege)?;
    let holds = |p: Permission| {
        if standing.has(p) {
            Ok(())
        } else {
            Err(FixtureRefusal::InsufficientPrivilege)
        }
    };
    let fixtures = &found.fixtures;
    let level = club_level(found);
    let table = data();
    let def_of = |owned: &Owned| {
        table
            .get(&owned.prefab)
            .ok_or(FixtureRefusal::InternalError)
    };
    let mut plan = FixturePlan::default();
    let pay = |plan: &mut FixturePlan, delta: i64| {
        let change = FixtureChange::Clubits {
            club,
            delta,
            cap: fixtures.cap(),
        };
        plan.changes.push(ClubChange::Fixture(change));
    };
    let row = |slot: u32, owned: Owned| {
        ClubChange::Fixture(FixtureChange::Fixture(FixtureRow {
            club,
            slot,
            prefab: owned.prefab,
            tier: owned.tier,
            paid_until: owned.paid_until,
            place: owned.place,
        }))
    };
    let short = |cost: i64| fixtures.clubits < cost;
    match request {
        Request::Buy { prefab } => {
            holds(Permission::FixturePurchaseUpgrade)?;
            let def = table
                .get(prefab)
                .filter(|def| def.sold)
                .ok_or(FixtureRefusal::BadFixtureType)?;
            if fixtures.owned_of(prefab).is_some() {
                return Err(FixtureRefusal::BadFixtureType);
            }
            if def.level > level + 1 {
                return Err(FixtureRefusal::InsufficientClubLevel);
            }
            if short(def.costs[0]) {
                return Err(FixtureRefusal::InsufficientCurrency);
            }
            pay(&mut plan, -def.costs[0]);
            let slot = fixtures.free_slot();
            let owned = Owned {
                prefab: def.prefab.clone(),
                tier: 0,
                paid_until: 0,
                place: None,
            };
            plan.changes.push(row(slot, owned));
            let bought = LogKind::FixturePurchased.at(now).by(actor);
            plan.log
                .push(bought.count(def.costs[0]).text(def.name_key()));
        }
        Request::Place {
            kind,
            index,
            slot,
            at,
            turns,
        } => {
            holds(Permission::FixtureAddRemove)?;
            let owned = fixtures
                .owned
                .get(slot)
                .ok_or(FixtureRefusal::NoFixtureInThatSlot)?;
            let def = def_of(owned)?;
            if def.kind != *kind {
                return Err(FixtureRefusal::BadFixtureType);
            }
            if !table.open(*kind, *index, level) {
                return Err(FixtureRefusal::SlotLocked);
            }
            if def.level > level + 1 {
                return Err(FixtureRefusal::InsufficientClubLevel);
            }
            if fixtures.at_place(*kind, *index).is_some() {
                return Err(FixtureRefusal::NoOpenSlot);
            }
            if owned.place.is_some() {
                return Err(FixtureRefusal::InternalError);
            }
            let place = FixturePlace {
                kind: *kind,
                index: *index,
                at: *at,
                turns: *turns,
                by: actor,
            };
            let mut placed = Owned {
                place: Some(place),
                ..owned.clone()
            };
            // The first rent, unless this period is paid (a fixture taken up and set down again).
            let rent = fixtures.rent(&placed);
            if placed.paid_until <= now {
                if short(rent) {
                    return Err(FixtureRefusal::InsufficientCurrency);
                }
                placed.paid_until = period_end(now);
                if rent > 0 {
                    pay(&mut plan, -rent);
                    let paid = LogKind::FixturePaidUpkeep.at(now).by(actor).count(rent);
                    plan.log
                        .push(paid.text(def.name_key()).detail(owned.tier.into()));
                }
            }
            plan.changes.push(row(*slot, placed));
            plan.stamp = Some(Stamp {
                blueprint: def.blueprint(owned.tier),
                at: *at,
                turns: *turns,
            });
            let added = LogKind::FixtureAdded.at(now).by(actor).text(def.name_key());
            plan.log.push(added.detail(owned.tier.into()));
        }
        Request::Remove { kind, index } => {
            holds(Permission::FixtureAddRemove)?;
            let (slot, owned) = fixtures
                .at_place(*kind, *index)
                .ok_or(FixtureRefusal::NoFixtureInThatSlot)?;
            let def = def_of(owned)?;
            let place = owned.place.ok_or(FixtureRefusal::InternalError)?;
            plan.unstamp = Some(Stamp {
                blueprint: def.blueprint(owned.tier),
                at: place.at,
                turns: place.turns,
            });
            plan.changes.push(row(
                slot,
                Owned {
                    place: None,
                    ..owned.clone()
                },
            ));
            let removed = LogKind::FixtureRemoved
                .at(now)
                .by(actor)
                .text(def.name_key());
            plan.log.push(removed.detail(owned.tier.into()));
        }
        Request::LevelUp { slot } => {
            holds(Permission::FixturePurchaseUpgrade)?;
            let owned = fixtures
                .owned
                .get(slot)
                .ok_or(FixtureRefusal::NoFixtureInThatSlot)?;
            let def = def_of(owned)?;
            let next = owned.tier + 1;
            let cost = *def
                .costs
                .get(usize::from(next))
                .ok_or(FixtureRefusal::AlreadyMaxLevel)?;
            if short(cost) {
                return Err(FixtureRefusal::InsufficientCurrency);
            }
            pay(&mut plan, -cost);
            plan.changes.push(row(
                *slot,
                Owned {
                    tier: next,
                    ..owned.clone()
                },
            ));
            if let Some(place) = owned.place {
                plan.unstamp = Some(Stamp {
                    blueprint: def.blueprint(owned.tier),
                    at: place.at,
                    turns: place.turns,
                });
                plan.stamp = Some(Stamp {
                    blueprint: def.blueprint(next),
                    at: place.at,
                    turns: place.turns,
                });
            }
            // No log type is the upgrade's own: a purchase of the tier (ours).
            let bought = LogKind::FixturePurchased.at(now).by(actor).count(cost);
            plan.log
                .push(bought.text(def.name_key()).detail(next.into()));
        }
        Request::Pay { kind, index } => {
            holds(Permission::FixturePurchaseUpgrade)?;
            let (slot, owned) = fixtures
                .at_place(*kind, *index)
                .ok_or(FixtureRefusal::NoFixtureInThatSlot)?;
            let def = def_of(owned)?;
            if fixtures.active(owned, now) {
                return Err(FixtureRefusal::AlreadyActive);
            }
            let rent = fixtures.rent(owned);
            if short(rent) {
                return Err(FixtureRefusal::InsufficientCurrency);
            }
            pay(&mut plan, -rent);
            let until = period_end(now);
            plan.changes.push(ClubChange::Fixture(FixtureChange::Paid {
                club,
                slot,
                until,
            }));
            let paid = LogKind::FixturePaidUpkeep.at(now).by(actor).count(rent);
            plan.log
                .push(paid.text(def.name_key()).detail(owned.tier.into()));
        }
        Request::Donate { clubits } => {
            if !donates(book, club, actor) {
                return Err(FixtureRefusal::InsufficientPrivilege);
            }
            let room = fixtures
                .cap()
                .map_or(i64::MAX, |cap| cap - fixtures.clubits);
            if *clubits <= 0 || *clubits > room {
                return Err(FixtureRefusal::InsufficientCurrency);
            }
            pay(&mut plan, *clubits);
            let donated = FixtureChange::Donated {
                club,
                account: actor,
                clubits: *clubits,
            };
            plan.changes.push(ClubChange::Fixture(donated));
            let donated = LogKind::ClubCurrencyDonated.at(now).by(actor);
            plan.log.push(donated.count(*clubits));
        }
        Request::Stand => {
            holds(Permission::FixtureInteract)?;
            let (_, market) = fixtures
                .owned_of("placeable/fixture/market")
                .ok_or(FixtureRefusal::NoFixtureInThatSlot)?;
            if !fixtures.active(market, now) {
                return Err(FixtureRefusal::NoFixtureInThatSlot);
            }
            let day = game_day(now);
            if fixtures.stand_day >= day {
                return Err(FixtureRefusal::AlreadyActive);
            }
            let room = fixtures
                .cap()
                .map_or(i64::MAX, |cap| cap - fixtures.clubits);
            let paid = table.stand[usize::from(market.tier.min(2))].min(room);
            if paid <= 0 {
                return Err(FixtureRefusal::InsufficientCurrency);
            }
            plan.changes
                .push(ClubChange::Fixture(FixtureChange::StandPaid { club, day }));
            pay(&mut plan, paid);
            let stand = LogKind::GeneratedItemIntoClubVault
                .at(now)
                .by(actor)
                .count(paid);
            plan.log
                .push(stand.text("$prefabs_item_currency_clubit_item_name"));
        }
    }
    Ok(plan)
}

/// The writes of `club`'s auto-pay at `now`, when it is on: each placed fixture whose period
/// ended paid to the period's end, in place order, while the vault holds its rent, and logged
/// as `book` numbers its log (31, actor 0; module docs).
#[must_use]
pub fn auto_pay(book: &Book, club: &Club, now: i64) -> Vec<ClubChange> {
    let mut changes = Vec::new();
    if !club.fixture_auto_pay {
        return changes;
    }
    let fixtures = &club.fixtures;
    let mut due: Vec<(FixturePlace, u32, &Owned)> = (fixtures.owned.iter())
        .filter_map(|(slot, owned)| Some((owned.place?, *slot, owned)))
        .filter(|(_, _, owned)| owned.paid_until <= now && fixtures.rent(owned) > 0)
        .collect();
    due.sort_by_key(|(place, ..)| (place.kind, place.index));
    let mut left = fixtures.clubits;
    for (_, slot, owned) in due {
        let rent = fixtures.rent(owned);
        if rent > left {
            continue;
        }
        left -= rent;
        let (id, until) = (club.id, period_end(now));
        let paid = FixtureChange::Clubits {
            club: id,
            delta: -rent,
            cap: None,
        };
        changes.push(ClubChange::Fixture(paid));
        changes.push(ClubChange::Fixture(FixtureChange::Paid {
            club: id,
            slot,
            until,
        }));
        let name = data()
            .get(&owned.prefab)
            .map(FixtureDef::name_key)
            .unwrap_or_default();
        let paid = LogKind::FixturePaidUpkeep.at(now).count(rent).text(name);
        let logged = book.log_change(&changes, id, paid.detail(owned.tier.into()));
        changes.push(logged);
    }
    changes
}
