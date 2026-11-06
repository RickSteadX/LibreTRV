//! The claims, `prefabs/claim/*.binfab`: what a claim key grants, as a recipe's claim result
//! names it (crafting design section 4).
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
//! field 0 of the object, each its type, its text, then its own fields (`quest_star_bar`). These
//! are kept.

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::LanguageTable;

    #[test]
    fn the_installs_claims_when_one_is_named() {
        let Some(root) = std::env::var_os("TROVE_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let claims = Claims::load(&install).unwrap();
        let english = LanguageTable::load(&install, "en").unwrap();
        // FACT, 103-457: the mastery claims of cubits give what their texts say (shop design S14).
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
    }
}
