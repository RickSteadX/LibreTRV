//! Placed objects: decorations, crafting stations and the other placeables that are entities
//! rather than blocks.

use rusqlite::{Connection, OptionalExtension, params};
use time::OffsetDateTime;

use crate::Store;
use crate::audit::{self, Actor, AuditRecord};
use crate::encoding;
use crate::error::{Result, StoreError};
use crate::ids::{AccountId, ObjectId, WorldId};
use crate::ts::{self, Ts};
use crate::worlds;

/// Longest prefab path an object may have, in bytes (the column's check).
pub const MAX_OBJECT_PATH: usize = 256;

/// Rotations are quarter turns, `0..OBJECT_ROTATIONS`.
pub const OBJECT_ROTATIONS: u8 = 4;

/// Tilts are the building tool's three bits, `0..OBJECT_TILTS`.
pub const OBJECT_TILTS: u8 = 8;

/// An object to place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewObject {
    /// The prefab it is spawned from, relative to `prefabs/` without the extension.
    pub path: String,
    /// The block cell it stands on.
    pub pos: [i32; 3],
    /// Quarter turns about the vertical axis, below [`OBJECT_ROTATIONS`].
    pub rotation: u8,
    /// How it hangs, below [`OBJECT_TILTS`]: 0 on a floor, 1 on the wall behind it.
    pub tilt: u8,
    /// The account that placed it; `None` for the server.
    pub owner: Option<AccountId>,
    /// The item it was placed from; `None` when the server placed it.
    pub item: Option<String>,
}

/// A placed object, as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedObject {
    /// Object id.
    pub id: ObjectId,
    /// World it stands in.
    pub world_id: WorldId,
    /// The prefab it is spawned from.
    pub path: String,
    /// The block cell it stands on.
    pub pos: [i32; 3],
    /// Quarter turns about the vertical axis.
    pub rotation: u8,
    /// How it hangs ([`NewObject::tilt`]).
    pub tilt: u8,
    /// The account that placed it; `None` for the server.
    pub owner: Option<AccountId>,
    /// The item it was placed from; `None` when the server placed it, and for objects placed
    /// before schema version 10.
    pub item: Option<String>,
    /// When it was placed.
    pub created_at: OffsetDateTime,
}

const OBJECT_COLUMNS: &str =
    "id, world_id, path, x, y, z, rotation, owner_id, created_at, item, tilt";

fn object_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PlacedObject> {
    Ok(PlacedObject {
        id: row.get(0)?,
        world_id: row.get(1)?,
        path: row.get(2)?,
        pos: [row.get(3)?, row.get(4)?, row.get(5)?],
        rotation: row.get(6)?,
        owner: row.get(7)?,
        created_at: row.get::<_, Ts>(8)?.0,
        item: row.get(9)?,
        tilt: row.get(10)?,
    })
}

fn check(object: &NewObject) -> Result<()> {
    let invalid = |path: &str| {
        path.is_empty() || path.len() > MAX_OBJECT_PATH || path.chars().any(char::is_control)
    };
    if invalid(&object.path) || object.item.as_deref().is_some_and(invalid) {
        return Err(StoreError::InvalidInput(format!(
            "an object's path and item must be 1 to {MAX_OBJECT_PATH} bytes without control characters"
        )));
    }
    check_turn(object.rotation, object.tilt)
}

fn check_turn(rotation: u8, tilt: u8) -> Result<()> {
    if rotation >= OBJECT_ROTATIONS || tilt >= OBJECT_TILTS {
        return Err(StoreError::InvalidInput(format!(
            "an object's rotation must be below {OBJECT_ROTATIONS} quarter turns, its tilt below \
             {OBJECT_TILTS}"
        )));
    }
    Ok(())
}

pub(crate) fn get(conn: &Connection, id: ObjectId) -> Result<Option<PlacedObject>> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT {OBJECT_COLUMNS} FROM placed_objects WHERE id = ?1"
        ))?
        .query_row([id], object_from_row)
        .optional()?)
}

fn insert(conn: &Connection, world: WorldId, object: &NewObject) -> Result<PlacedObject> {
    check(object)?;
    let [x, y, z] = object.pos;
    let mut put = conn.prepare_cached(&format!(
        "INSERT INTO placed_objects (world_id, path, x, y, z, rotation, owner_id, created_at, item,
                                     tilt)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         RETURNING {OBJECT_COLUMNS}"
    ))?;
    put.query_row(
        params![
            world,
            object.path,
            x,
            y,
            z,
            object.rotation,
            object.owner,
            Ts(ts::now()),
            object.item,
            object.tilt
        ],
        object_from_row,
    )
    .map_err(|err| {
        if encoding::is_unique_violation(&err) {
            StoreError::ObjectCellTaken {
                world,
                pos: object.pos,
            }
        } else if encoding::is_foreign_key_violation(&err) {
            match object.owner {
                Some(owner) if worlds::load_world(conn, world).is_ok() => {
                    StoreError::AccountNotFound(owner)
                }
                _ => StoreError::WorldNotFound(world),
            }
        } else {
            err.into()
        }
    })
}

/// Placed-object operations; obtained from [`Store::objects`].
pub struct PlacedObjects<'s> {
    pub(crate) store: &'s mut Store,
}

impl PlacedObjects<'_> {
    /// Places one object for a player (a gameplay write, not audited) and returns it.
    pub fn place(&mut self, world: WorldId, object: &NewObject) -> Result<PlacedObject> {
        insert(&self.store.conn, world, object)
    }

    /// Places `objects` in one transaction, all or none, with `audit`'s row when it is an admin
    /// action (a blueprint stamp), and returns them in order. Errors as [`PlacedObjects::place`].
    pub fn place_all(
        &mut self,
        world: WorldId,
        objects: &[NewObject],
        audit: Option<(Actor, &AuditRecord<'_>)>,
    ) -> Result<Vec<PlacedObject>> {
        let tx = self.store.conn.transaction()?;
        worlds::load_world(&tx, world)?;
        let placed = objects
            .iter()
            .map(|object| insert(&tx, world, object))
            .collect::<Result<Vec<_>>>()?;
        if let Some((actor, record)) = audit {
            audit::append(&tx, actor, record)?;
        }
        tx.commit()?;
        Ok(placed)
    }

    /// Removes one object for a player (a gameplay write, not audited) and returns it.
    pub fn remove(&mut self, id: ObjectId) -> Result<PlacedObject> {
        self.remove_all(&[id], None)?
            .pop()
            .ok_or(StoreError::ObjectNotFound(id))
    }

    /// Removes `ids` in one transaction, all or none, with `audit`'s row when it is an admin
    /// action, and returns them in order.
    pub fn remove_all(
        &mut self,
        ids: &[ObjectId],
        audit: Option<(Actor, &AuditRecord<'_>)>,
    ) -> Result<Vec<PlacedObject>> {
        let tx = self.store.conn.transaction()?;
        let mut removed = Vec::with_capacity(ids.len());
        for &id in ids {
            let object = get(&tx, id)?.ok_or(StoreError::ObjectNotFound(id))?;
            let held: i64 = tx
                .prepare_cached("SELECT COUNT(*) FROM chest_items WHERE object_id = ?1")?
                .query_row([id], |row| row.get(0))?;
            if held > 0 {
                return Err(StoreError::ObjectHoldsItems(id));
            }
            tx.prepare_cached("DELETE FROM placed_objects WHERE id = ?1")?
                .execute([id])?;
            removed.push(object);
        }
        if let Some((actor, record)) = audit {
            audit::append(&tx, actor, record)?;
        }
        tx.commit()?;
        Ok(removed)
    }

    /// Turns one object to `rotation` quarter turns, hung by `tilt`, in place, its id and storage
    /// kept (a gameplay write, not audited), and returns it.
    pub fn turn(&mut self, id: ObjectId, rotation: u8, tilt: u8) -> Result<PlacedObject> {
        check_turn(rotation, tilt)?;
        let conn = &self.store.conn;
        conn.execute(
            "UPDATE placed_objects SET rotation = ?2, tilt = ?3 WHERE id = ?1",
            params![id, rotation, tilt],
        )?;
        get(conn, id)?.ok_or(StoreError::ObjectNotFound(id))
    }

    /// The object with this id, if it is stored.
    pub fn get(&self, id: ObjectId) -> Result<Option<PlacedObject>> {
        get(&self.store.conn, id)
    }

    /// Every object of a world, ordered by id.
    pub fn list(&self, world: WorldId) -> Result<Vec<PlacedObject>> {
        worlds::load_world(&self.store.conn, world)?;
        let mut stmt = self.store.conn.prepare(&format!(
            "SELECT {OBJECT_COLUMNS} FROM placed_objects WHERE world_id = ?1 ORDER BY id"
        ))?;
        Ok(stmt
            .query_map([world], object_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
}
