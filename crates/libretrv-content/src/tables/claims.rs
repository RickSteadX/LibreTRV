//! The claims, `prefabs/claim/*.binfab`: what a claim key grants, as a recipe's claim result
//! names it.
//!
//! OBSERVED, the 103-457 install: 22 files, each a string map in its root field 0 from the claim
//! key to the claim. A claim's first section holds its own object, whose field 0 names its type
//! (`ClaimPrefab`, `ClaimCollectable`, `ClaimConveyance` and six more) and field 1 its display
//! text; the type's own fields follow, numbered from 0 again, as a requirement node's do. A
//! `ClaimCollectable` lists its collectables in field 0 of that object (`recipe_prismatic_*` a
//! recipe each); a `ClaimConveyance` names its own store product in field 0 after the object and
//! lists its grants, store product keys, in field 1 (`crafting_class_bard` grants
//! `PLAYERCLASS_BARD`); a `ClaimPoints` gives the cubits of field 0 after it, the raw int (its texts
//! name that amount, `$meta_rewardId_11_description` "500 Cubits"); a `ClaimPrefab` lists its
//! items in field 0 of the object, each a prefab and a count; a `ClaimCompound` lists claims in
//! field 0 of the object, each its type, its text, then its own fields (`quest_star_bar`); a
//! `ClaimTitleColor` gives the name colour (`KPlayerTitleColorType`) of field 0 after it for the
//! template's seconds (FACT, `prefabs/claim/titles.binfab`: the leaderboard prizes 604,800 s, the
//! friend phones' 86,400 and 43,200; INFERRED that those seconds are the colour's).

use std::collections::BTreeMap;

use serde::Serialize;

use super::recipes::Collectable;
use crate::binfab::{self, Field, Object, Value};
use crate::varint::zigzag;
use crate::{Error, Install};

/// The folder of the claim files.
pub const CLAIM_DIR: &str = "prefabs/claim";

/// What a claim grants (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Claim {
    /// Its type: `ClaimConveyance`, `ClaimCollectable`, ...
    pub kind: String,
    /// The store products a conveyance gives, its own by id.
    pub products: Vec<String>,
    /// A conveyance's grants, store product keys.
    pub grants: Vec<String>,
    /// A collectable claim's collectables.
    pub collectables: Vec<Collectable>,
    /// The cubits it gives.
    pub points: u32,
    /// The items it gives, each with its count.
    pub items: Vec<(String, u32)>,
    /// The name colour a `ClaimTitleColor` gives, `KPlayerTitleColorType`.
    pub title_colour: Option<i64>,
    /// The claim as the client reads it, every section, base first ([`template_claim`]); empty
    /// for a template not of that form.
    pub object: Vec<u8>,
    /// Its base section's f11: whether the install pays it at once.
    pub auto: bool,
    /// The template's f0, the seconds until it expires: 0 for none, -1 never (INFERRED).
    pub expires_in: i64,
    /// The template's f2, its `KClaimExpirationType`: 1 at the daily reset, 2 the weekly (FACT
    /// enum; INFERRED meaning).
    pub expiry: i64,
}

impl Claim {
    /// The claim of a map value's sections (module docs).
    fn read(sections: &[Object<'_>]) -> Self {
        let fields: Vec<_> = sections
            .iter()
            .flat_map(|section| &section.fields)
            .collect();
        let at = fields
            .iter()
            .position(|field| field.number == 1 && field.value.as_object().is_some());
        let Some((own, after)) =
            at.and_then(|at| Some((fields[at].value.as_object()?, &fields[at + 1..])))
        else {
            return Self::default();
        };
        let mut claim = Self {
            kind: own.str(0).unwrap_or_default().to_owned(),
            ..Self::default()
        };
        let own_fields = own.fields.get(2..).unwrap_or_default().iter();
        claim.add(
            own.str(0).unwrap_or_default(),
            own_fields.chain(after.iter().copied()),
        );
        if let Some((_, object)) = template_claim(sections) {
            let auto = object[0].get(11).and_then(Value::as_zigzag);
            (claim.object, claim.auto) = (binfab::encode_sections(&object), auto == Some(1));
        }
        let seconds = sections.first().and_then(|first| first.get(0)?.as_f32());
        claim.expires_in = seconds.unwrap_or_default() as i64;
        let expiry = sections.last().and_then(|last| last.get(2));
        claim.expiry = expiry.and_then(Value::as_zigzag).unwrap_or_default();
        claim
    }

    /// Adds what a claim of `kind` of its own `fields` gives (module docs).
    fn add<'f>(&mut self, kind: &str, fields: impl Iterator<Item = &'f Field<'f>>) {
        let items = |value: &'f Value<'f>| value.as_items().unwrap_or_default().iter();
        for field in fields {
            let value = &field.value;
            match (kind, field.number) {
                ("ClaimConveyance", 0) => self.products.extend(value.as_str().map(str::to_owned)),
                ("ClaimConveyance", 1) => self
                    .grants
                    .extend(items(value).filter_map(|grant| grant.as_str().map(str::to_owned))),
                ("ClaimCollectable", 0) => self.collectables.extend(
                    items(value)
                        .filter_map(|item| item.as_sections()?.first())
                        .map(Collectable::read),
                ),
                ("ClaimPoints", 0) => {
                    let raw = match value {
                        Value::Signed(points) => zigzag(*points),
                        _ => value.as_varint().unwrap_or_default(),
                    };
                    let raw = u32::try_from(raw).unwrap_or(u32::MAX);
                    self.points = self.points.saturating_add(raw);
                }
                ("ClaimPrefab", 0) => self.items.extend(items(value).filter_map(|item| {
                    let item = item.as_sections()?.first()?;
                    let count = item.get(1).and_then(Value::as_zigzag)?;
                    Some((item.str(0)?.to_owned(), u32::try_from(count).ok()?))
                })),
                ("ClaimTitleColor", 0) => self.title_colour = value.as_zigzag(),
                ("ClaimCompound", 0) => {
                    for part in items(value).filter_map(Value::as_sections) {
                        let fields: Vec<_> =
                            part.iter().flat_map(|section| &section.fields).collect();
                        let kind = fields.first().and_then(|field| field.value.as_str());
                        self.add(kind.unwrap_or_default(), fields.into_iter().skip(2));
                    }
                }
                _ => {}
            }
        }
    }
}

/// A template's claim as the client reads it: the class its polymorphicobject's f0 names, and the
/// claim's sections, base first (FACT: the client reads the polymorphicobject's f1 as every section
/// of that class). A template is a `ClaimTemplate` (FACT, visitor `FUN_14058bfe0`: f0 the expiry
/// seconds, f1 the claim, f2 the expiry type) that holds its claim as a field, so the tree reader
/// ([`binfab::parse_sections`]) ends f1's object, and the polymorphicobject, at the claim's
/// first END: the claim's second section lands in the polymorphicobject after its f1, each later
/// one in a section of the template, and the polymorphicobject's own END closes one more, empty,
/// before the template's last, which holds f2. `None` for a template not of that form.
#[must_use]
pub fn template_claim<'a>(template: &[Object<'a>]) -> Option<(&'a str, Vec<Object<'a>>)> {
    let (first, later) = template.split_first()?;
    let at = first.fields.iter().position(|field| field.number == 1)?;
    let holder = first.fields[at].value.as_object()?;
    let mut sections = vec![
        holder.get(1)?.as_object()?.clone(),
        Object {
            fields: holder.fields.get(2..)?.to_vec(),
        },
        Object {
            fields: first.fields[at + 1..].to_vec(),
        },
    ];
    sections.extend(later.iter().cloned());
    // The template's last section, and the polymorphicobject's END before it.
    let claim = sections.len().checked_sub(2)?;
    if !sections[claim].fields.is_empty() {
        return None;
    }
    sections.truncate(claim);
    Some((holder.str(0)?, sections))
}

/// Every claim, by key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Claims {
    claims: BTreeMap<String, Claim>,
}

impl Claims {
    /// Reads every file of [`CLAIM_DIR`] ([`Claims::parse`]); a key two files hold keeps the
    /// later file's claim.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut claims = BTreeMap::new();
        for entry in install.entries_in_dir(CLAIM_DIR) {
            claims.extend(Self::parse(&install.read_entry(entry)?).claims);
        }
        Ok(Self { claims })
    }

    /// The claims of one file.
    #[must_use]
    pub fn parse(data: &[u8]) -> Self {
        let doc = binfab::parse_sections(data);
        let claims = match doc.root().and_then(|root| root.get(0)) {
            Some(Value::StringMap { entries, .. }) => entries
                .iter()
                .filter_map(|(key, value)| {
                    let key = std::str::from_utf8(key).ok()?.to_owned();
                    Some((key, Claim::read(value.as_sections()?)))
                })
                .collect(),
            _ => BTreeMap::new(),
        };
        Self { claims }
    }

    /// These claims (for tests and hand-made content).
    #[must_use]
    pub fn from_claims(claims: impl IntoIterator<Item = (String, Claim)>) -> Self {
        Self {
            claims: claims.into_iter().collect(),
        }
    }

    /// The claim of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Claim> {
        self.claims.get(key)
    }

    /// How many claims there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.claims.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.claims.is_empty()
    }
}

/// The Star Bar's data, `prefabs/quest/questhistory.binfab`.
pub const STAR_BAR_PATH: &str = "prefabs/quest/questhistory.binfab";

/// The claims the Star Bar's fills pay, field 0 of [`STAR_BAR_PATH`] (FACT, 103-457: five
/// `StarBarFillReward`s `{0: claim, 1: Patron claim}`, `quest_star_bar` to `_5`). Its field 1,
/// the quests' claim limits, is not read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StarBarTiers {
    /// Each fill's claim and its Patron claim, in order.
    pub tiers: Vec<(String, String)>,
}

impl StarBarTiers {
    /// The tiers of a questhistory file.
    #[must_use]
    pub fn parse(data: &[u8]) -> Self {
        let doc = binfab::parse_sections(data);
        let tiers = doc
            .root()
            .and_then(|root| root.items(0))
            .unwrap_or_default();
        let tiers = tiers
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|tier| Some((tier.str(0)?.to_owned(), tier.str(1)?.to_owned())));
        Self {
            tiers: tiers.collect(),
        }
    }

    /// Reads [`STAR_BAR_PATH`]; none when the install lacks it.
    ///
    /// # Errors
    ///
    /// [`Error`] when it cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        if install.entry(STAR_BAR_PATH).is_none() {
            return Ok(Self::default());
        }
        Ok(Self::parse(&install.read(STAR_BAR_PATH)?))
    }

    /// The claim the next fill pays after `fills`, a Patron's for `patron`; the last tier's once
    /// every fill is done (the client then hides the bar, FACT `FUN_140365290`).
    #[must_use]
    pub fn next(&self, fills: usize, patron: bool) -> Option<&str> {
        let (claim, patrons) = self.tiers.get(fills).or(self.tiers.last())?;
        Some(if patron { patrons } else { claim })
    }
}

/// The New Player Rewards' schedule, of the exe's `prefabs/dailylogin/`.
pub const NEW_PLAYER_PATH: &str = "prefabs/dailylogin/newplayer.binfab";

/// A daily login schedule (FACT, 103-457 [`NEW_PLAYER_PATH`]: f0 whether it runs, f1 its
/// `KLoginRewardType`, `NewPlayer` 0, f2 each day's claim and f3 its Patron claim).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LoginSchedule {
    /// Whether it runs; the client opens no window for one that does not.
    pub enabled: bool,
    /// Its id, the 0x350 entry's f3.
    pub id: i64,
    /// Each day's claim, then each day's Patron claim.
    pub days: Vec<String>,
    /// See [`LoginSchedule::days`].
    pub patron: Vec<String>,
}

impl LoginSchedule {
    /// The schedule of a dailylogin file.
    #[must_use]
    pub fn parse(data: &[u8]) -> Self {
        let doc = binfab::parse_sections(data);
        let Some(root) = doc.root() else {
            return Self::default();
        };
        let claims = |field| {
            let items = root.items(field).unwrap_or_default().iter();
            items.filter_map(Value::as_str).map(str::to_owned).collect()
        };
        Self {
            enabled: root
                .get(0)
                .and_then(Value::as_varint)
                .is_some_and(|v| v != 0),
            id: root.get(1).and_then(Value::as_zigzag).unwrap_or(-1),
            days: claims(2),
            patron: claims(3),
        }
    }

    /// Reads [`NEW_PLAYER_PATH`]; none when the install lacks it.
    ///
    /// # Errors
    ///
    /// [`Error`] when it cannot be read.
    pub fn load(install: &Install) -> Result<Option<Self>, Error> {
        if install.entry(NEW_PLAYER_PATH).is_none() {
            return Ok(None);
        }
        Ok(Some(Self::parse(&install.read(NEW_PLAYER_PATH)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::LanguageTable;

    #[test]
    fn the_installs_claims_when_one_is_named() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let claims = Claims::load(&install).unwrap();
        let english = LanguageTable::load(&install, "en").unwrap();
        // FACT, 103-457: the mastery claims of cubits give what their texts say.
        let mut cubits = 0;
        for id in 1..=1_000 {
            let Some(claim) = claims.get(&format!("meta_rewardId_{id}")) else {
                continue;
            };
            if claim.points > 0 {
                let text = english.get(&format!("$meta_rewardId_{id}_description"));
                assert_eq!(text, Some(&format!("{} Cubits", claim.points)[..]));
                cubits += claim.points;
            }
        }
        assert_eq!(cubits, 19_000);
        let credits = claims.get("meta_rewardId_31").unwrap();
        assert_eq!(credits.products, ["MASTERY_CREDITS_100_31"]);
        // The Star Bar's: 500 cubits, 500 flux and a Diamond Dragonite (WIKI-ts says so too).
        let bar = claims.get("quest_star_bar").unwrap();
        let flux = ("item/crafting/flux".to_owned(), 500);
        let dragonite = ("item/crafting/dragondiamond".to_owned(), 1);
        assert_eq!((bar.points, &bar.items[..]), (500, &[flux, dragonite][..]));
        // A leaflet's waits a day; a tome's pays at once.
        let leaflet = claims.get("leaflet_depths_chocolatealgae").unwrap();
        assert_eq!((leaflet.auto, leaflet.expires_in), (false, 86_400));
        assert!(claims.get("tome_flux").unwrap().auto);
        // The mastery board's prize: name colour 4 for a week (FACT, prefabs/claim/titles).
        let prize = claims.get("mastery_leaderboard_title").unwrap();
        assert_eq!((prize.title_colour, prize.expires_in), (Some(4), 604_800));
        let tiers = StarBarTiers::load(&install).unwrap();
        assert_eq!(tiers.tiers.len(), 5);
        // The weekdays' stat rows: Wednesday's GemEfficiency +10, Saturday's two.
        let bonuses = crate::tables::DailyBonuses::load(&install).unwrap();
        let days = bonuses.stats.iter().map(|(day, rows)| (*day, rows.len()));
        assert_eq!(days.collect::<Vec<_>>(), [(2, 1), (3, 1), (5, 2), (6, 1)]);
        assert_eq!((bonuses.on(2)[0].stat, bonuses.on(2)[0].amount), (33, 10.0));
        assert_eq!(tiers.next(4, true), Some("quest_star_bar_patron_5"));
        // The seven New Player days, the first of cubits alone, 1,000 by the raw int the mastery
        // texts confirm.
        let days = LoginSchedule::load(&install).unwrap().unwrap();
        assert_eq!((days.enabled, days.id, days.days.len()), (true, 0, 7));
        assert_eq!(days.patron[6], "newplayer_patronbonus_dayseven");
        let first = claims.get(&days.days[0]).unwrap();
        assert_eq!(
            (first.points, first.items.len(), first.auto),
            (1_000, 0, true)
        );
        // The tomes' and a leaflet's fills (0x284).
        let tome = |path: &str| {
            let prefab = install.read(&format!("prefabs/{path}.binfab")).unwrap();
            let tome = crate::tables::item_def(path, &prefab)
                .unwrap()
                .tome
                .unwrap();
            (tome.cap, tome.legendary, tome.reward)
        };
        let leaflet = "item/crafting/runecrafting/leaflets/leaflet_chocolatealgae";
        let fills = [
            "collections/tome/flux",
            "collections/tome/catastrophe_legendary",
            leaflet,
        ];
        let wanted = [
            (20_000, false, "tome_flux"),
            (100_000, true, "tome_catastrophe"),
            (20_000, false, "leaflet_depths_chocolatealgae"),
        ];
        assert_eq!(
            fills.map(tome),
            wanted.map(|(n, l, k)| (n, l, k.to_owned()))
        );
        assert!(claims.get("tome_flux").is_some());
        // A leaflet is food for the Edible slot, so any class equips it.
        let prefab = install.read(&format!("prefabs/{leaflet}.binfab")).unwrap();
        let def = crate::tables::item_def(leaflet, &prefab).unwrap();
        let equip = def.equip.map(|equip| (equip.slot_type, equip.class));
        assert_eq!(
            (def.item_type, equip),
            (-1, Some((crate::tables::slot_type::EDIBLE, -1)))
        );
    }
}
