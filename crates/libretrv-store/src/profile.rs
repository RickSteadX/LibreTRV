//! Imported and locally played profile data: characters (one per class), inventory, collections,
//! account-level profile metadata, and pre-import snapshots.

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::Store;
use crate::accounts;
use crate::audit::{self, Actor, AuditRecord};
use crate::claims::{self, ClaimRow};
use crate::cornerstones::{self, Cornerstone};
use crate::encoding::{self, json_column, json_param};
use crate::error::{Result, StoreError};
use crate::ids::AccountId;
use crate::items::{self, ItemRow};
use crate::market;
use crate::metrics;
use crate::shop;
use crate::titles;
use crate::ts::{self, Ts};

/// Version of the canonical profile JSON used for snapshots and profile hashes. It is 2 since it
/// holds the held items, 3 since its cornerstone names its slot, and 4 since it holds the wallet
/// and the account's entitlements. It is 5 since it holds its claims, 6 since it holds its counters
/// and scores, 7 since it holds its market listings, and 8 since it holds its titles and name
/// colours.
pub(crate) const CANONICAL_FORMAT: u32 = 8;

/// Progress of one class.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Character {
    /// Class identifier as used by the protocol.
    pub class_id: u32,
    /// Class level.
    pub level: u32,
    /// Experience; never negative.
    pub xp: i64,
    /// Prestige / mastery tier.
    pub prestige: u32,
    /// Equipped gear, decoded from the profile messages (structure owned by trvd).
    pub gear: Option<Value>,
}

/// One inventory slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryItem {
    /// Slot index.
    pub slot: u32,
    /// Encoded item, or `None` for a slot emptied in play. The empty row is kept (instead of
    /// deleting it) so that a merge re-import cannot bring the item back.
    #[serde(with = "encoding::hex_bytes_opt")]
    pub item_blob: Option<Vec<u8>>,
}

/// One unlocked collectible (mount, wing, style, ally, ...).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionEntry {
    /// Collection kind, e.g. `mount`.
    pub kind: String,
    /// Identifier of the collectible within its kind.
    pub key: String,
    /// When it was unlocked, if known (stored in UTC with microsecond precision).
    #[serde(with = "ts::serde_opt")]
    pub unlocked_at: Option<OffsetDateTime>,
}

/// Account-level profile data that is not per class.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProfileMeta {
    /// Class the player was last playing.
    pub active_class_id: Option<u32>,
    /// Further decoded account-level game fields (structure owned by trvd); never login data.
    pub extra: Option<Value>,
}

/// A live profile row together with its local-modification flag.
#[derive(Clone, Debug, PartialEq)]
pub struct Tracked<T> {
    /// Row content.
    pub value: T,
    /// Set by gameplay writes; cleared when an import writes the row.
    pub modified_locally: bool,
}

/// All live profile rows of an account (cornerstones are versioned separately, see
/// [`crate::cornerstones`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    /// Characters ordered by class id.
    pub characters: Vec<Tracked<Character>>,
    /// Inventory ordered by slot.
    pub inventory: Vec<Tracked<InventoryItem>>,
    /// Collections ordered by kind, then key.
    pub collections: Vec<Tracked<CollectionEntry>>,
    /// Profile metadata, if any was imported or written.
    pub meta: Option<Tracked<ProfileMeta>>,
    /// Held items ([`crate::items`]), by container, then slot; never imported.
    pub items: Vec<ItemRow>,
}

impl Profile {
    /// True when the account has no profile rows at all.
    pub fn is_empty(&self) -> bool {
        self.characters.is_empty()
            && self.inventory.is_empty()
            && self.collections.is_empty()
            && self.meta.is_none()
            && self.items.is_empty()
    }
}

/// A canonical JSON copy of an account's live profile, written before every applied import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileSnapshot {
    /// Row id.
    pub id: i64,
    /// Account the snapshot belongs to.
    pub account_id: AccountId,
    /// When it was taken.
    pub taken_at: OffsetDateTime,
    /// Why it was taken, e.g. `before import.apply`.
    pub reason: String,
    /// Canonical profile JSON (see [`Profiles::canonical_json`]); its SHA-256 is the
    /// `before_hash` of the import's audit row.
    pub snapshot_json: String,
}

pub(crate) fn validate_character(character: &Character) -> Result<()> {
    if character.xp < 0 {
        return Err(StoreError::InvalidInput(format!(
            "class {}: xp must not be negative",
            character.class_id
        )));
    }
    Ok(())
}

pub(crate) fn validate_collection(entry: &CollectionEntry) -> Result<()> {
    // SQLite's length() stops at the first NUL, so a NUL would also trip the CHECK constraints.
    if entry.kind.is_empty()
        || entry.key.is_empty()
        || entry.kind.contains('\0')
        || entry.key.contains('\0')
    {
        return Err(StoreError::InvalidInput(
            "collection kind and key must be non-empty and free of NUL characters".into(),
        ));
    }
    if let Some(unlocked_at) = entry.unlocked_at {
        ts::format(unlocked_at).map_err(|err| {
            StoreError::InvalidInput(format!(
                "collection {}/{}: unlocked_at: {err}",
                entry.kind, entry.key
            ))
        })?;
    }
    Ok(())
}

/// `account`'s characters, by class id.
fn characters(conn: &Connection, account: AccountId) -> Result<Vec<Tracked<Character>>> {
    let mut statement = conn.prepare_cached(
        "SELECT class_id, level, xp, prestige, gear_json, modified_locally
         FROM characters WHERE account_id = ?1 ORDER BY class_id",
    )?;
    let characters = statement
        .query_map([account], |row| {
            Ok(Tracked {
                value: Character {
                    class_id: row.get(0)?,
                    level: row.get(1)?,
                    xp: row.get(2)?,
                    prestige: row.get(3)?,
                    gear: json_column(row, 4)?,
                },
                modified_locally: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(characters)
}

pub(crate) fn load(conn: &Connection, account: AccountId) -> Result<Profile> {
    let mut inventory = conn.prepare_cached(
        "SELECT slot, item_blob, modified_locally FROM inventory WHERE account_id = ?1 ORDER BY slot",
    )?;
    let inventory = inventory
        .query_map([account], |row| {
            Ok(Tracked {
                value: InventoryItem {
                    slot: row.get(0)?,
                    item_blob: row.get(1)?,
                },
                modified_locally: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut collections = conn.prepare_cached(
        "SELECT kind, key, unlocked_at, modified_locally
         FROM collections WHERE account_id = ?1 ORDER BY kind, key",
    )?;
    let collections = collections
        .query_map([account], |row| {
            Ok(Tracked {
                value: CollectionEntry {
                    kind: row.get(0)?,
                    key: row.get(1)?,
                    unlocked_at: row.get::<_, Option<Ts>>(2)?.map(|ts| ts.0),
                },
                modified_locally: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let meta = conn
        .prepare_cached(
            "SELECT active_class_id, extra_json, modified_locally FROM profile_meta WHERE account_id = ?1",
        )?
        .query_row(
            [account],
            |row| {
                Ok(Tracked {
                    value: ProfileMeta {
                        active_class_id: row.get(0)?,
                        extra: json_column(row, 1)?,
                    },
                    modified_locally: row.get(2)?,
                })
            },
        )
        .optional()?;

    Ok(Profile {
        characters: characters(conn, account)?,
        inventory,
        collections,
        meta,
        items: items::load(conn, account)?,
    })
}

pub(crate) fn write_character(
    conn: &Connection,
    account: AccountId,
    character: &Character,
    modified_locally: bool,
) -> rusqlite::Result<()> {
    conn.prepare_cached(
        "INSERT INTO characters (account_id, class_id, level, xp, prestige, gear_json, modified_locally)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (account_id, class_id) DO UPDATE SET
             level = excluded.level, xp = excluded.xp, prestige = excluded.prestige,
             gear_json = excluded.gear_json, modified_locally = excluded.modified_locally",
    )?
    .execute(params![
        account,
        character.class_id,
        character.level,
        character.xp,
        character.prestige,
        json_param(character.gear.as_ref()),
        modified_locally,
    ])?;
    Ok(())
}

pub(crate) fn write_inventory(
    conn: &Connection,
    account: AccountId,
    item: &InventoryItem,
    modified_locally: bool,
) -> rusqlite::Result<()> {
    conn.prepare_cached(
        "INSERT INTO inventory (account_id, slot, item_blob, modified_locally) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (account_id, slot) DO UPDATE SET
             item_blob = excluded.item_blob, modified_locally = excluded.modified_locally",
    )?
    .execute(params![account, item.slot, item.item_blob, modified_locally])?;
    Ok(())
}

pub(crate) fn write_collection(
    conn: &Connection,
    account: AccountId,
    entry: &CollectionEntry,
    modified_locally: bool,
) -> rusqlite::Result<()> {
    conn.prepare_cached(
        "INSERT INTO collections (account_id, kind, key, unlocked_at, modified_locally) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (account_id, kind, key) DO UPDATE SET
             unlocked_at = excluded.unlocked_at, modified_locally = excluded.modified_locally",
    )?
    .execute(params![
        account,
        entry.kind,
        entry.key,
        entry.unlocked_at.map(Ts),
        modified_locally,
    ])?;
    Ok(())
}

pub(crate) fn write_meta(
    conn: &Connection,
    account: AccountId,
    meta: &ProfileMeta,
    modified_locally: bool,
) -> rusqlite::Result<()> {
    conn.prepare_cached(
        "INSERT INTO profile_meta (account_id, active_class_id, extra_json, modified_locally) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (account_id) DO UPDATE SET
             active_class_id = excluded.active_class_id, extra_json = excluded.extra_json,
             modified_locally = excluded.modified_locally",
    )?
    .execute(params![
        account,
        meta.active_class_id,
        json_param(meta.extra.as_ref()),
        modified_locally,
    ])?;
    Ok(())
}

/// Sets `key` of `account`'s profile `extra` to `value`, marked modified locally, in the caller's
/// transaction.
pub(crate) fn set_extra(
    conn: &Connection,
    account: AccountId,
    key: &str,
    value: Value,
) -> Result<()> {
    let meta = conn
        .prepare_cached(
            "SELECT active_class_id, extra_json FROM profile_meta WHERE account_id = ?1",
        )?
        .query_row([account], |row| Ok((row.get(0)?, json_column(row, 1)?)))
        .optional()?;
    let (active_class_id, extra) = meta.unwrap_or_default();
    let mut extra = extra.filter(Value::is_object).unwrap_or_else(|| json!({}));
    extra[key] = value;
    let meta = ProfileMeta {
        active_class_id,
        extra: Some(extra),
    };
    write_meta(conn, account, &meta, true).map_err(|err| map_account_fk(err, account))
}

fn tracked_value<T: Serialize>(row: &Tracked<T>) -> Result<Value> {
    let mut value = serde_json::to_value(&row.value)
        .map_err(|err| StoreError::Corrupt(format!("profile row does not serialise: {err}")))?;
    if let Value::Object(map) = &mut value {
        map.insert("modified_locally".into(), Value::Bool(row.modified_locally));
    }
    Ok(value)
}

/// Canonical JSON of the account's live profile rows, its wallet, entitlements, claims, counters,
/// scores, market listings, titles and name colours, plus a reference to its latest cornerstone revision in any slot
/// (revision, slot, size, SHA-256 and fixtures; voxels are versioned in `cornerstones`).
pub(crate) fn canonical_json(conn: &Connection, account: AccountId) -> Result<String> {
    let profile = load(conn, account)?;
    let cornerstone = cornerstones::latest(conn, account, None)?;
    let shop = (
        shop::load(conn, account)?.unwrap_or_default(),
        shop::entitlements_json(conn, account)?,
    );
    let claims = claims::load(conn, account)?;
    let counters = metrics::canonical(conn, account)?;
    let listings = market::seller_json(conn, account)?;
    canonical_json_of(
        &profile,
        cornerstone.as_ref(),
        shop,
        &claims,
        counters,
        listings,
        titles::canonical(conn, account)?,
    )
}

fn canonical_json_of(
    profile: &Profile,
    cornerstone: Option<&Cornerstone>,
    (wallet, entitlements): (shop::Wallet, Value),
    claims: &[ClaimRow],
    (metrics, board_scores): (Value, Value),
    market_listings: Value,
    (titles, name_colours): (Value, Value),
) -> Result<String> {
    let rows = |values: Result<Vec<Value>>| values.map(Value::Array);
    let value = json!({
        "format": CANONICAL_FORMAT,
        "characters": rows(profile.characters.iter().map(tracked_value).collect())?,
        "inventory": rows(profile.inventory.iter().map(tracked_value).collect())?,
        "collections": rows(profile.collections.iter().map(tracked_value).collect())?,
        "profile_meta": profile.meta.as_ref().map(tracked_value).transpose()?,
        "items": serde_json::to_value(&profile.items)
            .map_err(|err| StoreError::Corrupt(format!("an item row does not serialise: {err}")))?,
        "cornerstone": cornerstone.map(|c| json!({
            "revision": c.revision,
            "slot": c.slot,
            "voxel_len": c.voxel_blob.len(),
            "voxel_sha256": encoding::sha256_hex(&c.voxel_blob),
            "fixtures": c.fixtures,
        })),
        "wallet": wallet,
        "entitlements": entitlements,
        "claims": serde_json::to_value(claims)
            .map_err(|err| StoreError::Corrupt(format!("a claim row does not serialise: {err}")))?,
        "metrics": metrics,
        "board_scores": board_scores,
        "market_listings": market_listings,
        "titles": titles,
        "name_colours": name_colours,
    });
    Ok(encoding::canonical_json(&value))
}

/// Hex SHA-256 of [`canonical_json`].
pub(crate) fn hash(conn: &Connection, account: AccountId) -> Result<String> {
    Ok(encoding::sha256_hex(
        canonical_json(conn, account)?.as_bytes(),
    ))
}

pub(crate) fn insert_snapshot(
    conn: &Connection,
    account: AccountId,
    reason: &str,
    snapshot_json: &str,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO profile_snapshots (account_id, taken_at, reason, snapshot_json) VALUES (?1, ?2, ?3, ?4)",
        params![account, Ts(ts::now()), reason, snapshot_json],
    )?;
    Ok(conn.last_insert_rowid())
}

pub(crate) fn map_account_fk(err: rusqlite::Error, account: AccountId) -> StoreError {
    if encoding::is_foreign_key_violation(&err) {
        StoreError::AccountNotFound(account)
    } else {
        err.into()
    }
}

/// Holds each of `granted` (a collection kind and key) as a gameplay row of `account` unlocked
/// now, a row held already kept; for each, whether it was new.
fn insert_collections(
    conn: &Connection,
    account: AccountId,
    granted: &[(&str, &str)],
) -> Result<Vec<bool>> {
    let now = ts::now();
    let mut new = Vec::with_capacity(granted.len());
    for &(kind, key) in granted {
        let entry = CollectionEntry {
            kind: kind.to_owned(),
            key: key.to_owned(),
            unlocked_at: Some(now),
        };
        validate_collection(&entry)?;
        let added = conn
            .prepare_cached(
                "INSERT OR IGNORE INTO collections (account_id, kind, key, unlocked_at, modified_locally)
                 VALUES (?1, ?2, ?3, ?4, 1)",
            )?
            .execute(params![account, kind, key, Ts(now)])?;
        new.push(added > 0);
    }
    Ok(new)
}

/// Profile reads and gameplay writes; obtained from [`Store::profile`].
pub struct Profiles<'s> {
    pub(crate) store: &'s mut Store,
}

/// The collection kind owned classes are kept under: one row per class, its key the class file
/// stem (e.g. `gunslinger`), written when a class is granted.
pub const CLASS_COLLECTION: &str = "class";

/// The collection kind unlocked recipes are kept under: one row per recipe a player unlocked,
/// its key the recipe id. The recipes every player knows have no row.
pub const RECIPE_COLLECTION: &str = "recipe";

/// The collection kind earned badges are kept under: one row per badge tier a player earned, its
/// key the badge prefab.
pub const BADGE_COLLECTION: &str = "badge";

/// The audit action of [`Profiles::reset`].
pub const RESET_ACTION: &str = "account.reset_profile";

/// What trvd does when it takes a migration's marker ([`Profiles::take_marker`]), audited as
/// the server.
#[derive(Debug, Default)]
pub struct MarkerWork<'a> {
    /// Collection rows to hold: account, kind, key.
    pub rows: Vec<(AccountId, String, String)>,
    /// Values of `profile_meta`'s `extra` to set: account, key, value.
    pub extras: Vec<(AccountId, &'a str, Value)>,
    /// Audit rows: account, action, note.
    pub audits: Vec<(AccountId, &'a str, String)>,
}

/// What [`Profiles::reset`] did: the snapshot it took and the rows it removed, per table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResetReport {
    /// The `profile_snapshots` row holding the profile as it was.
    pub snapshot: i64,
    /// Rows removed from `characters`.
    pub characters: u64,
    /// Rows removed from `inventory`.
    pub inventory: u64,
    /// Rows removed from `collections` (owned classes included).
    pub collections: u64,
    /// Rows removed from `profile_meta` (0 or 1).
    pub profile_meta: u64,
    /// Rows removed from `items`.
    pub items: u64,
    /// Rows removed from `wallets` (0 or 1), each balance closed in the ledger first.
    pub wallets: u64,
    /// Rows removed from `account_entitlements`.
    pub entitlements: u64,
    /// Rows removed from `claims`.
    pub claims: u64,
    /// Rows removed from `player_metrics`.
    pub metrics: u64,
    /// Rows removed from `board_scores`.
    pub board_scores: u64,
    /// Rows removed from `market_listings`: its listings, whatever their state.
    pub listings: u64,
    /// Rows removed from `titles` and `name_colours`.
    pub titles: u64,
    /// Hex SHA-256 of the canonical profile before the reset (the snapshot's).
    pub before_hash: String,
    /// Hex SHA-256 of the canonical profile after it (the latest cornerstone revision only).
    pub after_hash: String,
}

impl ResetReport {
    /// All rows removed.
    pub fn removed(&self) -> u64 {
        self.characters
            + self.inventory
            + self.collections
            + self.profile_meta
            + self.items
            + self.wallets
            + self.entitlements
            + self.claims
            + self.metrics
            + self.board_scores
            + self.listings
            + self.titles
    }
}

impl std::fmt::Display for ResetReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "snapshot {}; removed characters {}, inventory {}, collections {}, profile_meta {}, \
             items {}, wallets {}, account_entitlements {}, claims {}, player_metrics {}, \
             board_scores {}, market_listings {}, titles {}",
            self.snapshot,
            self.characters,
            self.inventory,
            self.collections,
            self.profile_meta,
            self.items,
            self.wallets,
            self.entitlements,
            self.claims,
            self.metrics,
            self.board_scores,
            self.listings,
            self.titles
        )
    }
}

impl Profiles<'_> {
    /// All live profile rows of an account.
    pub fn load(&self, account: AccountId) -> Result<Profile> {
        accounts::ensure_exists(&self.store.conn, account)?;
        load(&self.store.conn, account)
    }

    /// `account`'s characters, by class id, read alone.
    pub fn characters(&self, account: AccountId) -> Result<Vec<Character>> {
        accounts::ensure_exists(&self.store.conn, account)?;
        let rows = characters(&self.store.conn, account)?;
        Ok(rows.into_iter().map(|row| row.value).collect())
    }

    /// The class `account` was last playing ([`ProfileMeta::active_class_id`]), read alone.
    pub fn active_class(&self, account: AccountId) -> Result<Option<u32>> {
        accounts::ensure_exists(&self.store.conn, account)?;
        let class = (self.store.conn)
            .prepare_cached("SELECT active_class_id FROM profile_meta WHERE account_id = ?1")?
            .query_row([account], |row| row.get(0))
            .optional()?;
        Ok(class.flatten())
    }

    /// Gameplay write of the class `account` is playing, keeping the rest of its profile metadata;
    /// marks it modified locally.
    pub fn set_active_class_local(&mut self, account: AccountId, class_id: u32) -> Result<()> {
        (self.store.conn)
            .prepare_cached(
                "INSERT INTO profile_meta (account_id, active_class_id, modified_locally)
                 VALUES (?1, ?2, 1)
                 ON CONFLICT (account_id) DO UPDATE SET
                     active_class_id = excluded.active_class_id, modified_locally = 1",
            )?
            .execute(params![account, class_id])
            .map_err(|err| map_account_fk(err, account))?;
        Ok(())
    }

    /// Whether `account` holds no item, character, inventory slot or owned class.
    pub fn is_blank(&self, account: AccountId) -> Result<bool> {
        accounts::ensure_exists(&self.store.conn, account)?;
        let holds: bool = (self.store.conn)
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM items WHERE account_id = ?1)
                     OR EXISTS (SELECT 1 FROM characters WHERE account_id = ?1)
                     OR EXISTS (SELECT 1 FROM inventory WHERE account_id = ?1)
                     OR EXISTS (SELECT 1 FROM collections WHERE account_id = ?1 AND kind = ?2)",
            )?
            .query_row(params![account, CLASS_COLLECTION], |row| row.get(0))?;
        Ok(!holds)
    }

    /// The value of `key` in `account`'s profile `extra`, read alone: `None` without one.
    pub fn extra(&self, account: AccountId, key: &str) -> Result<Option<Value>> {
        let extra = (self.store.conn)
            .prepare_cached("SELECT extra_json FROM profile_meta WHERE account_id = ?1")?
            .query_row([account], |row| {
                let text = row.get_ref(0)?.as_str_or_null()?.unwrap_or_default();
                encoding::json_field(text, key).map_err(|err| {
                    rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(err))
                })
            })
            .optional()?;
        Ok(extra.flatten())
    }

    /// Canonical JSON of the live profile (sorted keys, rows in key order, `modified_locally`
    /// included, latest cornerstone by revision and digest). This is what snapshots store.
    pub fn canonical_json(&self, account: AccountId) -> Result<String> {
        accounts::ensure_exists(&self.store.conn, account)?;
        canonical_json(&self.store.conn, account)
    }

    /// Hex SHA-256 of [`Profiles::canonical_json`]; the import audit rows record it before and
    /// after an apply.
    pub fn hash(&self, account: AccountId) -> Result<String> {
        accounts::ensure_exists(&self.store.conn, account)?;
        hash(&self.store.conn, account)
    }

    /// Pre-import snapshots of an account, oldest first.
    pub fn snapshots(&self, account: AccountId) -> Result<Vec<ProfileSnapshot>> {
        let mut stmt = self.store.conn.prepare(
            "SELECT id, account_id, taken_at, reason, snapshot_json
             FROM profile_snapshots WHERE account_id = ?1 ORDER BY id",
        )?;
        let snapshots = stmt
            .query_map([account], |row| {
                Ok(ProfileSnapshot {
                    id: row.get(0)?,
                    account_id: row.get(1)?,
                    taken_at: row.get::<_, Ts>(2)?.0,
                    reason: row.get(3)?,
                    snapshot_json: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(snapshots)
    }

    /// Gameplay write of a character; marks it modified locally.
    pub fn upsert_character_local(
        &mut self,
        account: AccountId,
        character: &Character,
    ) -> Result<()> {
        validate_character(character)?;
        write_character(&self.store.conn, account, character, true)
            .map_err(|err| map_account_fk(err, account))
    }

    /// Gameplay writes of classes' level, experience and prestige, in one transaction: each row
    /// is `(account, class_id, level, xp, prestige)`, keeps the gear its class has stored (none
    /// for a new row) and is marked modified locally. Nothing is written when one row fails.
    pub fn upsert_progress_local(
        &mut self,
        rows: &[(AccountId, u32, u32, i64, u32)],
    ) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        {
            let mut put = tx.prepare_cached(
                "INSERT INTO characters (account_id, class_id, level, xp, prestige, modified_locally)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1)
                 ON CONFLICT (account_id, class_id) DO UPDATE SET
                     level = excluded.level, xp = excluded.xp, prestige = excluded.prestige,
                     modified_locally = 1",
            )?;
            for &(account, class_id, level, xp, prestige) in rows {
                validate_character(&Character {
                    class_id,
                    level,
                    xp,
                    prestige,
                    gear: None,
                })?;
                put.execute(params![account, class_id, level, xp, prestige])
                    .map_err(|err| map_account_fk(err, account))?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Gameplay write of an inventory slot (`item_blob: None` empties it); marks it modified
    /// locally.
    pub fn upsert_inventory_local(
        &mut self,
        account: AccountId,
        item: &InventoryItem,
    ) -> Result<()> {
        write_inventory(&self.store.conn, account, item, true)
            .map_err(|err| map_account_fk(err, account))
    }

    /// Gameplay unlock of a collectible; marks it modified locally.
    pub fn upsert_collection_local(
        &mut self,
        account: AccountId,
        entry: &CollectionEntry,
    ) -> Result<()> {
        validate_collection(entry)?;
        write_collection(&self.store.conn, account, entry, true)
            .map_err(|err| map_account_fk(err, account))
    }

    /// The classes `account` owns: the keys of its [`CLASS_COLLECTION`] rows, sorted.
    pub fn owned_classes(&self, account: AccountId) -> Result<Vec<String>> {
        self.collection_keys(account, CLASS_COLLECTION)
    }

    /// Gameplay grant of the class `key` ([`Profiles::grant_collection_local`]).
    pub fn grant_class_local(&mut self, account: AccountId, key: &str) -> Result<bool> {
        self.grant_collection_local(account, CLASS_COLLECTION, key)
    }

    /// The keys of `account`'s collection rows of kind `kind`, sorted.
    pub fn collection_keys(&self, account: AccountId, kind: &str) -> Result<Vec<String>> {
        let mut statement = self.store.conn.prepare_cached(
            "SELECT key FROM collections WHERE account_id = ?1 AND kind = ?2 ORDER BY key",
        )?;
        let keys = statement
            .query_map(params![account, kind], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(keys)
    }

    /// Every collection row of `account` as `(kind, key)`, sorted.
    pub fn collection_rows(&self, account: AccountId) -> Result<Vec<(String, String)>> {
        let mut statement = self.store.conn.prepare_cached(
            "SELECT kind, key FROM collections WHERE account_id = ?1 ORDER BY kind, key",
        )?;
        let rows = statement
            .query_map([account], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Whether the marker `name` a migration left in `lb_state` for trvd's next start is there
    /// ([`Profiles::take_marker`]).
    pub fn has_marker(&self, name: &str) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM lb_state WHERE name = ?1)";
        Ok(self.store.conn.query_row(sql, [name], |row| row.get(0))?)
    }

    /// Does what the marker `name` asks, in one transaction with its removal: holds each
    /// collection row of `work` (a row held already is kept), sets each of its extras and
    /// appends its audit rows.
    pub fn take_marker(&mut self, name: &str, work: &MarkerWork<'_>) -> Result<bool> {
        let tx = self.store.conn.transaction()?;
        if tx.execute("DELETE FROM lb_state WHERE name = ?1", [name])? == 0 {
            return Ok(false);
        }
        let now = ts::now();
        for (account, kind, key) in &work.rows {
            let entry = CollectionEntry {
                kind: kind.clone(),
                key: key.clone(),
                unlocked_at: Some(now),
            };
            validate_collection(&entry)?;
            tx.prepare_cached(
                "INSERT OR IGNORE INTO collections (account_id, kind, key, unlocked_at, modified_locally)
                 VALUES (?1, ?2, ?3, ?4, 1)",
            )?
            .execute(params![account, kind, key, Ts(now)])
            .map_err(|err| map_account_fk(err, *account))?;
        }
        for (account, key, value) in &work.extras {
            set_extra(&tx, *account, key, value.clone())?;
        }
        for (account, action, note) in &work.audits {
            let target = account.audit_target();
            let record = AuditRecord {
                action,
                target: Some(&target),
                note: Some(note),
                ..AuditRecord::default()
            };
            audit::append(&tx, Actor::server(), &record)?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Gameplay grant of `key` of collection kind `kind`: a row unlocked now, marked modified
    /// locally. Returns whether the account did not have it before.
    pub fn grant_collection_local(
        &mut self,
        account: AccountId,
        kind: &str,
        key: &str,
    ) -> Result<bool> {
        let held: bool = self
            .store
            .conn
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM collections
                 WHERE account_id = ?1 AND kind = ?2 AND key = ?3)",
            )?
            .query_row(params![account, kind, key], |row| row.get(0))?;
        if held {
            return Ok(false);
        }
        self.upsert_collection_local(
            account,
            &CollectionEntry {
                kind: kind.to_owned(),
                key: key.to_owned(),
                unlocked_at: Some(ts::now()),
            },
        )?;
        Ok(true)
    }

    /// Gameplay grants of `granted` (each a collection kind and key, as
    /// [`Profiles::grant_collection_local`] writes one). They come with a gameplay write of
    /// `account`'s slots ([`crate::Items::write`]: `filled` and `emptied`) in the same
    /// transaction, all or none. This is what a used item unlocks, stored with the item's
    /// take.
    pub fn grant_collections_with_items(
        &mut self,
        account: AccountId,
        granted: &[(&str, &str)],
        (filled, emptied): (&[ItemRow], &[(u32, u32)]),
    ) -> Result<Vec<bool>> {
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, account)?;
        let new = insert_collections(&tx, account, granted)?;
        items::write(&tx, account, filled, emptied, crate::ItemSource::World)?;
        tx.commit()?;
        Ok(new)
    }

    /// Gameplay grants of `granted` (each a collection kind and key, as
    /// [`Profiles::grant_collection_local`] writes one). They come with `actor`'s audit row of
    /// `action` and `note` on `account`, in one transaction, all or none. This is what trvd
    /// settles at its start (a store costume's pieces).
    pub fn grant_collections_audited(
        &mut self,
        actor: Actor,
        account: AccountId,
        granted: &[(&str, &str)],
        (action, note): (&str, &str),
    ) -> Result<usize> {
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, account)?;
        let new = insert_collections(&tx, account, granted)?;
        let target = account.audit_target();
        let record = AuditRecord {
            action,
            target: Some(&target),
            note: Some(note),
            ..AuditRecord::default()
        };
        audit::append(&tx, actor, &record)?;
        tx.commit()?;
        Ok(new.into_iter().filter(|added| *added).count())
    }

    /// Gameplay removal of `key` of collection kind `kind`. Returns whether the account had it.
    pub fn remove_collection_local(
        &mut self,
        account: AccountId,
        kind: &str,
        key: &str,
    ) -> Result<bool> {
        let removed = self
            .store
            .conn
            .prepare_cached(
                "DELETE FROM collections WHERE account_id = ?1 AND kind = ?2 AND key = ?3",
            )?
            .execute(params![account, kind, key])?;
        Ok(removed > 0)
    }

    /// Wipes the account's profile in one transaction. It snapshots it into `profile_snapshots`
    /// (reason `before account.reset_profile`). It deletes its characters, inventory,
    /// collections (owned classes included), profile metadata and held items. It deletes its
    /// wallet (each balance closed by a ledger row), entitlements, claims, counters, scores and
    /// market listings. It writes an `account.reset_profile` audit row with the hashes before
    /// and after.
    pub fn reset(&mut self, actor: Actor, account: AccountId) -> Result<ResetReport> {
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, account)?;
        let before_json = canonical_json(&tx, account)?;
        let before_hash = encoding::sha256_hex(before_json.as_bytes());
        let reason = format!("before {RESET_ACTION}");
        let snapshot = insert_snapshot(&tx, account, &reason, &before_json)?;
        let mut removed = [0u64; 11];
        for (count, table) in removed.iter_mut().zip([
            "characters",
            "inventory",
            "collections",
            "profile_meta",
            "items",
            "claims",
            "player_metrics",
            "board_scores",
            "market_listings",
            "titles",
            "name_colours",
        ]) {
            let deleted = tx.execute(
                &format!("DELETE FROM {table} WHERE account_id = ?1"),
                [account],
            )?;
            *count = u64::try_from(deleted).unwrap_or(u64::MAX);
        }
        let [characters, inventory, collections, profile_meta, items, ..] = removed;
        let [.., claims, metrics, board_scores, listings, titles, colours] = removed;
        let (wallets, entitlements) = shop::close(&tx, account, RESET_ACTION)?;
        let report = ResetReport {
            snapshot,
            characters,
            inventory,
            collections,
            profile_meta,
            items,
            wallets,
            entitlements,
            claims,
            metrics,
            board_scores,
            listings,
            titles: titles + colours,
            before_hash,
            after_hash: hash(&tx, account)?,
        };
        let note = report.to_string();
        let target = account.audit_target();
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: RESET_ACTION,
                target: Some(&target),
                before_hash: Some(&report.before_hash),
                after_hash: Some(&report.after_hash),
                note: Some(&note),
            },
        )?;
        tx.commit()?;
        Ok(report)
    }

    /// Sets each `(key, value)` of `extras` in `account`'s profile `extra`, keeping the rest, in
    /// one transaction that reads and writes the `profile_meta` row alone; marks it modified
    /// locally.
    pub fn set_extras(&mut self, account: AccountId, extras: &[(&str, &Value)]) -> Result<()> {
        self.set_extras_with_items(account, extras, (&[], &[]))
    }

    /// [`Profiles::set_extras`] with a gameplay write of `account`'s slots
    /// ([`crate::Items::write`]: `filled` and `emptied`) in the same transaction, all or none: a
    /// change its items pay for, stored with them.
    pub fn set_extras_with_items(
        &mut self,
        account: AccountId,
        extras: &[(&str, &Value)],
        (filled, emptied): (&[ItemRow], &[(u32, u32)]),
    ) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        for &(key, value) in extras {
            set_extra(&tx, account, key, value.clone())?;
        }
        items::write(&tx, account, filled, emptied, crate::ItemSource::World)?;
        tx.commit()?;
        Ok(())
    }

    /// Gameplay write of the profile metadata; marks it modified locally.
    pub fn upsert_profile_meta_local(
        &mut self,
        account: AccountId,
        meta: &ProfileMeta,
    ) -> Result<()> {
        write_meta(&self.store.conn, account, meta, true)
            .map_err(|err| map_account_fk(err, account))
    }
}
