//! The claims, `prefabs/claim/*.binfab`: what a claim key grants, as a recipe's claim result
//! names it (crafting design section 4).
//!
//! OBSERVED, the 103-457 install: 22 files, each a string map in its root field 0 from the claim
//! key to the claim. A claim's first section holds its own object, whose field 0 names its type
//! (`ClaimPrefab`, `ClaimCollectable`, `ClaimConveyance` and six more) and field 1 its display
//! text; the type's own fields follow, numbered from 0 again, as a requirement node's do. A
//! `ClaimCollectable` lists its collectables in field 0 of that object (`recipe_prismatic_*` a
//! recipe each); a `ClaimConveyance` lists its grants, store product keys, in field 1 after the
//! object (`crafting_class_bard` grants `PLAYERCLASS_BARD`). Only these two lists are kept.

use std::collections::BTreeMap;

use serde::Serialize;

use super::recipes::Collectable;
use crate::binfab::{self, Object, Value};
use crate::{Error, Install};

/// The folder of the claim files.
pub const CLAIM_DIR: &str = "prefabs/claim";

/// What a claim grants (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Claim {
    /// Its type: `ClaimConveyance`, `ClaimCollectable`, ...
    pub kind: String,
    /// A conveyance's grants, store product keys.
    pub grants: Vec<String>,
    /// A collectable claim's collectables.
    pub collectables: Vec<Collectable>,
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
        let kind = own.str(0).unwrap_or_default();
        let own_fields = match kind {
            "ClaimCollectable" => own.fields.get(2..).unwrap_or_default(),
            _ => &[],
        };
        let after = if kind == "ClaimConveyance" {
            after
        } else {
            &[]
        };
        Self {
            kind: kind.to_owned(),
            grants: after
                .iter()
                .filter(|field| field.number == 1)
                .filter_map(|field| field.value.as_items())
                .flatten()
                .filter_map(|grant| grant.as_str().map(str::to_owned))
                .collect(),
            collectables: own_fields
                .iter()
                .filter(|field| field.number == 0)
                .filter_map(|field| field.value.as_items())
                .flatten()
                .filter_map(|item| item.as_sections()?.first())
                .map(Collectable::read)
                .collect(),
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
