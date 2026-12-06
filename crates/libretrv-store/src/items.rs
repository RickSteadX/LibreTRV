//! Held items: what each player holds in its containers, one row per filled slot.
//!
//! A row names its container by the component's registry index (203 the bag, 224 the class
//! inventory, ...), the slot in it (for the gem inventory, the gem slot's id
//! `class × 0x10000 + index`), the item's prefab (owned by trvd and libretrv-world; the store only
//! checks its length and that it holds no control character), its count, at least 1, and what it
//! holds beyond its prefab as JSON (owned by libretrv-world; `None` for a plain item). An empty slot
//! has no row. Entity ids are not stored: a player's items take fresh ids each time they are
//! loaded. Which containers a player has and how many slots each holds are libretrv-world's.
//!
//! The import's `inventory` table stays the import's. Gameplay writes are not audited;
//! [`crate::Profiles::reset`] snapshots the rows with the rest of the profile and removes them.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Store;
use crate::accounts;
use crate::encoding::{json_column, json_param};
use crate::error::{Result, StoreError};
use crate::ids::AccountId;
use crate::ledger::ItemSource;
use crate::profile::map_account_fk;

/// Longest prefab path an item may name, in bytes (the column's check).
pub const MAX_ITEM_PREFAB: usize = 256;

/// One filled slot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemRow {
    /// The container's registry index.
    pub container: u32,
    /// The slot in it; for the gem inventory, the gem slot's id.
    pub slot: u32,
    /// The item's prefab, relative to `prefabs/` without the extension.
    pub prefab: String,
    /// How many, at least 1.
    pub count: u32,
    /// What the item holds beyond its prefab; `None` for a plain item.
    pub data: Option<Value>,
}

fn check(row: &ItemRow) -> Result<()> {
    if row.container == 0 {
        return Err(StoreError::InvalidInput(
            "an item's container must not be 0".into(),
        ));
    }
    check_stack(&row.prefab, row.count)
}

/// Refuses a prefab the column cannot hold and an empty stack.
fn check_stack(prefab: &str, count: u32) -> Result<()> {
    if prefab.is_empty() || prefab.len() > MAX_ITEM_PREFAB || prefab.chars().any(char::is_control) {
        return Err(StoreError::InvalidInput(format!(
            "an item's prefab must be 1 to {MAX_ITEM_PREFAB} bytes without control characters"
        )));
    }
    if count == 0 {
        return Err(StoreError::InvalidInput(
            "an item's count must be at least 1".into(),
        ));
    }
    Ok(())
}

/// Every held item of `account`, by container, then slot.
pub(crate) fn load(conn: &Connection, account: AccountId) -> Result<Vec<ItemRow>> {
    let mut statement = conn.prepare_cached(
        "SELECT container, slot, prefab, count, data_json FROM items
         WHERE account_id = ?1 ORDER BY container, slot",
    )?;
    let rows = statement
        .query_map([account], |row| {
            Ok(ItemRow {
                container: row.get(0)?,
                slot: row.get(1)?,
                prefab: row.get(2)?,
                count: row.get(3)?,
                data: json_column(row, 4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Writes `account`'s slots as [`Items::write`] says, in the caller's transaction, which an error
/// must roll back, with what they net in the item ledger, from `source` ([`crate::ledger`]).
pub(crate) fn write(
    conn: &Connection,
    account: AccountId,
    filled: &[ItemRow],
    emptied: &[(u32, u32)],
    source: ItemSource,
) -> Result<()> {
    for row in filled {
        check(row)?;
    }
    crate::ledger::note(conn, account, (filled, emptied), source)?;
    let mut upsert = conn.prepare_cached(
        "INSERT INTO items (account_id, container, slot, prefab, count, data_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (account_id, container, slot) DO UPDATE SET
             prefab = excluded.prefab, count = excluded.count,
             data_json = excluded.data_json",
    )?;
    for row in filled {
        upsert
            .execute(params![
                account,
                row.container,
                row.slot,
                row.prefab,
                row.count,
                json_param(row.data.as_ref()),
            ])
            .map_err(|err| map_account_fk(err, account))?;
    }
    let mut delete = conn.prepare_cached(
        "DELETE FROM items WHERE account_id = ?1 AND container = ?2 AND slot = ?3",
    )?;
    for (container, slot) in emptied {
        delete.execute(params![account, container, slot])?;
    }
    Ok(())
}

/// Held-item operations; obtained from [`Store::items`].
pub struct Items<'s> {
    pub(crate) store: &'s mut Store,
}

impl Items<'_> {
    /// Every held item of `account`, by container, then slot.
    ///
    /// # Errors
    ///
    /// [`StoreError::AccountNotFound`].
    pub fn load(&self, account: AccountId) -> Result<Vec<ItemRow>> {
        accounts::ensure_exists(&self.store.conn, account)?;
        load(&self.store.conn, account)
    }

    /// A gameplay write of some of `account`'s slots, in one transaction, all or none: each row
    /// of `filled` is what its slot holds now, and each `(container, slot)` of `emptied` holds
    /// nothing now. A slot named in both ends up empty.
    ///
    /// # Errors
    ///
    /// [`StoreError::AccountNotFound`], [`StoreError::InvalidInput`] for a row out of range
    /// (nothing is written then).
    pub fn write(
        &mut self,
        account: AccountId,
        filled: &[ItemRow],
        emptied: &[(u32, u32)],
    ) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, account)?;
        write(&tx, account, filled, emptied, ItemSource::World)?;
        tx.commit()?;
        Ok(())
    }

    /// Every stored item with data, the players' and the community and club chests', given to
    /// `change`; each new data it returns replaces the item's. With `apply`, every change is
    /// written in one transaction with an audit row of `action` (target none, a note of the count);
    /// without, nothing is written. Returns the changed items, each with its new data.
    ///
    /// The store cannot tell whether trvd holds an item in memory; trvd runs it with no player in a
    /// world and its chests written first, then reads its chests again.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlite`] when a read or a write fails; nothing is written then.
    pub fn rewrite_data(
        &mut self,
        actor: crate::Actor,
        action: &str,
        apply: bool,
        mut change: impl FnMut(&StoredData) -> Option<Value>,
    ) -> Result<Vec<(StoredData, Value)>> {
        let tx = self.store.conn.transaction()?;
        let mut stored = Vec::new();
        {
            let mut read = |sql: &str,
                            holder: &dyn Fn(&rusqlite::Row<'_>) -> rusqlite::Result<ItemHolder>|
             -> Result<()> {
                let mut statement = tx.prepare(sql)?;
                let rows = statement.query_map([], |row| {
                    Ok(StoredData {
                        holder: holder(row)?,
                        slot: row.get(2)?,
                        prefab: row.get(3)?,
                        data: json_column(row, 4)?.unwrap_or(Value::Null),
                    })
                })?;
                for row in rows {
                    stored.push(row?);
                }
                Ok(())
            };
            read(
                "SELECT account_id, container, slot, prefab, data_json FROM items
                 WHERE data_json IS NOT NULL ORDER BY account_id, container, slot",
                &|row| {
                    Ok(ItemHolder::Account {
                        account: row.get(0)?,
                        container: row.get(1)?,
                    })
                },
            )?;
            read(
                "SELECT object_id, 0, slot, prefab, data_json FROM chest_items
                 WHERE data_json IS NOT NULL ORDER BY object_id, slot",
                &|row| Ok(ItemHolder::Chest(row.get(0)?)),
            )?;
            read(
                "SELECT club_id, officer, slot, prefab, data_json FROM club_chest_items
                 WHERE data_json IS NOT NULL ORDER BY club_id, officer, slot",
                &|row| {
                    Ok(ItemHolder::ClubChest {
                        club: row.get(0)?,
                        officer: row.get(1)?,
                    })
                },
            )?;
        }
        let changed: Vec<(StoredData, Value)> = (stored.into_iter())
            .filter_map(|item| {
                let new = change(&item)?;
                Some((item, new))
            })
            .collect();
        if !apply {
            return Ok(changed);
        }
        for (item, new) in &changed {
            let data = json_param(Some(new));
            match item.holder {
                ItemHolder::Account { account, container } => tx.execute(
                    "UPDATE items SET data_json = ?1 WHERE account_id = ?2 AND container = ?3 AND slot = ?4",
                    params![data, account, container, item.slot],
                )?,
                ItemHolder::Chest(object) => tx.execute(
                    "UPDATE chest_items SET data_json = ?1 WHERE object_id = ?2 AND slot = ?3",
                    params![data, object, item.slot],
                )?,
                ItemHolder::ClubChest { club, officer } => tx.execute(
                    "UPDATE club_chest_items SET data_json = ?1
                     WHERE club_id = ?2 AND officer = ?3 AND slot = ?4",
                    params![data, club, officer, item.slot],
                )?,
            };
        }
        let note = format!("{} items", changed.len());
        crate::audit::note(&tx, actor, action, "items", &note)?;
        tx.commit()?;
        Ok(changed)
    }

    /// A gameplay write of `held`, players' slots and chests' together, in one transaction, all
    /// or none: the flush of one world's item state, so that a move between a player and a chest
    /// is stored whole or not at all ([`crate::trades`]).
    ///
    /// # Errors
    ///
    /// As [`Items::write`], [`ChestItems::write`] and [`ClubChestItems::write`]; nothing is
    /// written then.
    pub fn write_held(&mut self, held: &crate::Held<'_>) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        crate::trades::write_held(&tx, held, ItemSource::World)?;
        tx.commit()?;
        Ok(())
    }
}

/// Whose storage a stored item lies in ([`Items::rewrite_data`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemHolder {
    /// A player's container, by its registry index.
    Account {
        /// The account.
        account: AccountId,
        /// The container.
        container: u32,
    },
    /// A placed object's own storage, a community chest's.
    Chest(crate::ObjectId),
    /// A club's Club Chest, or its officer chest with `officer`.
    ClubChest {
        /// The club.
        club: crate::ClubId,
        /// Whether it is the officer chest.
        officer: bool,
    },
}

/// A stored item with data, as [`Items::rewrite_data`] gives it to its change.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredData {
    /// Whose storage.
    pub holder: ItemHolder,
    /// Its slot there.
    pub slot: u32,
    /// The item's prefab.
    pub prefab: String,
    /// What it holds beyond its prefab.
    pub data: Value,
}

/// One filled slot of a placed object's own storage (a community chest's; schema version 7).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChestRow {
    /// The slot.
    pub slot: u32,
    /// The item's prefab, relative to `prefabs/` without the extension.
    pub prefab: String,
    /// How many, at least 1.
    pub count: u32,
    /// What the item holds beyond its prefab; `None` for a plain item.
    pub data: Option<Value>,
}

fn chest_row_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChestRow> {
    Ok(ChestRow {
        slot: row.get(0)?,
        prefab: row.get(1)?,
        count: row.get(2)?,
        data: json_column(row, 3)?,
    })
}

/// What placed objects hold in their own storage; obtained from [`Store::chest_items`].
pub struct ChestItems<'s> {
    pub(crate) store: &'s mut Store,
}

impl ChestItems<'_> {
    /// Every item `object` holds, by slot.
    ///
    /// # Errors
    ///
    /// [`StoreError::ObjectNotFound`].
    pub fn load(&self, object: crate::ObjectId) -> Result<Vec<ChestRow>> {
        if crate::objects::get(&self.store.conn, object)?.is_none() {
            return Err(StoreError::ObjectNotFound(object));
        }
        let mut statement = self.store.conn.prepare_cached(
            "SELECT slot, prefab, count, data_json FROM chest_items
             WHERE object_id = ?1 ORDER BY slot",
        )?;
        let rows = statement
            .query_map([object], chest_row_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// A gameplay write of some of `object`'s slots, in one transaction, all or none, as
    /// [`Items::write`] writes a player's.
    ///
    /// # Errors
    ///
    /// [`StoreError::ObjectNotFound`], [`StoreError::InvalidInput`] for a row out of range.
    pub fn write(
        &mut self,
        object: crate::ObjectId,
        filled: &[ChestRow],
        emptied: &[u32],
    ) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        write_chest(&tx, object, filled, emptied)?;
        tx.commit()?;
        Ok(())
    }
}

/// Writes `object`'s slots as [`ChestItems::write`] says, in the caller's transaction, which an
/// error must roll back.
pub(crate) fn write_chest(
    conn: &Connection,
    object: crate::ObjectId,
    filled: &[ChestRow],
    emptied: &[u32],
) -> Result<()> {
    for row in filled {
        check_stack(&row.prefab, row.count)?;
    }
    if crate::objects::get(conn, object)?.is_none() {
        return Err(StoreError::ObjectNotFound(object));
    }
    let mut upsert = conn.prepare_cached(
        "INSERT INTO chest_items (object_id, slot, prefab, count, data_json)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (object_id, slot) DO UPDATE SET
             prefab = excluded.prefab, count = excluded.count,
             data_json = excluded.data_json",
    )?;
    for row in filled {
        upsert.execute(params![
            object,
            row.slot,
            row.prefab,
            row.count,
            json_param(row.data.as_ref()),
        ])?;
    }
    let mut delete =
        conn.prepare_cached("DELETE FROM chest_items WHERE object_id = ?1 AND slot = ?2")?;
    for slot in emptied {
        delete.execute(params![object, slot])?;
    }
    Ok(())
}

/// What clubs' chests hold (schema version 21): each club's Club Chest and its officer chest, one
/// storage each whatever chests of it are placed; obtained from [`Store::club_chest_items`]. A
/// disbanded club's rows stay (the store never destroys a deposited item).
pub struct ClubChestItems<'s> {
    pub(crate) store: &'s mut Store,
}

impl ClubChestItems<'_> {
    /// Every item `club`'s chest holds (its officer chest with `officer`), by slot.
    ///
    /// # Errors
    ///
    /// [`StoreError::ClubNotFound`].
    pub fn load(&self, club: crate::ClubId, officer: bool) -> Result<Vec<ChestRow>> {
        known_club(&self.store.conn, club)?;
        let mut statement = self.store.conn.prepare_cached(
            "SELECT slot, prefab, count, data_json FROM club_chest_items
             WHERE club_id = ?1 AND officer = ?2 ORDER BY slot",
        )?;
        let rows = statement
            .query_map(params![club, officer], chest_row_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// A gameplay write of some of the slots of `club`'s chest (its officer chest with
    /// `officer`), in one transaction, all or none, as [`ChestItems::write`] writes a placed
    /// chest's.
    ///
    /// # Errors
    ///
    /// [`StoreError::ClubNotFound`], [`StoreError::InvalidInput`] for a row out of range.
    pub fn write(
        &mut self,
        club: crate::ClubId,
        officer: bool,
        filled: &[ChestRow],
        emptied: &[u32],
    ) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        write_club_chest(&tx, club, officer, filled, emptied)?;
        tx.commit()?;
        Ok(())
    }
}

/// [`StoreError::ClubNotFound`] unless `club` has a row, live or disbanded.
fn known_club(conn: &Connection, club: crate::ClubId) -> Result<()> {
    let found: Option<i64> = conn
        .prepare_cached("SELECT 1 FROM clubs WHERE id = ?1")?
        .query_row([club], |row| row.get(0))
        .optional()?;
    found.map(|_| ()).ok_or(StoreError::ClubNotFound(club))
}

/// Writes `club`'s chest's slots (its officer chest's with `officer`) as
/// [`ClubChestItems::write`] says, in the caller's transaction, which an error must roll back.
pub(crate) fn write_club_chest(
    conn: &Connection,
    club: crate::ClubId,
    officer: bool,
    filled: &[ChestRow],
    emptied: &[u32],
) -> Result<()> {
    for row in filled {
        check_stack(&row.prefab, row.count)?;
    }
    known_club(conn, club)?;
    let mut upsert = conn.prepare_cached(
        "INSERT INTO club_chest_items (club_id, officer, slot, prefab, count, data_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (club_id, officer, slot) DO UPDATE SET
             prefab = excluded.prefab, count = excluded.count,
             data_json = excluded.data_json",
    )?;
    for row in filled {
        upsert.execute(params![
            club,
            officer,
            row.slot,
            row.prefab,
            row.count,
            json_param(row.data.as_ref()),
        ])?;
    }
    let mut delete = conn.prepare_cached(
        "DELETE FROM club_chest_items WHERE club_id = ?1 AND officer = ?2 AND slot = ?3",
    )?;
    for slot in emptied {
        delete.execute(params![club, officer, slot])?;
    }
    Ok(())
}
