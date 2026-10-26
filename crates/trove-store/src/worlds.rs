//! World instances and their protected areas.
//!
//! Protected areas are inclusive axis-aligned boxes in block coordinates. The store only records
//! them; troved enforces them by refusing block edits inside any area. For per-edit checks troved
//! should cache [`Worlds::protected_areas`] in memory and use [`Aabb::contains`];
//! [`Worlds::is_protected`] is the uncached query.

use std::fmt;

use rusqlite::{Connection, OptionalExtension, params};
use time::OffsetDateTime;
use tracing::info;

use crate::Store;
use crate::audit::{self, Actor, AuditRecord};
use crate::error::{Result, StoreError};
use crate::ids::{AreaId, WorldId};
use crate::ts::{self, Ts};

text_enum! {
    /// What a world instance is for.
    pub enum WorldKind("world kind") {
        /// The shared hub.
        Hub => "hub",
        /// A procedurally generated adventure world.
        Adventure => "adventure",
        /// A player's cornerstone world.
        Cornerstone => "cornerstone",
    }
}

/// A world instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct World {
    /// World id.
    pub id: WorldId,
    /// Unique name used by admins (`trovectl world ...`).
    pub name: String,
    /// What the world is for.
    pub kind: WorldKind,
    /// Generation seed, if the world is generated.
    pub seed: Option<i64>,
    /// Content/worldgen profile the world was created with (opaque to the store).
    pub profile_id: Option<String>,
    /// When the world was created.
    pub created_at: OffsetDateTime,
    /// Whether every player can damage every other here ([`Worlds::set_pvp`]); off by default.
    pub pvp: bool,
    /// Whether the world's official protection holds ([`Worlds::set_protection`]): its map data
    /// goes to the clients as captured, column owners and protected cells included. On by
    /// default; off, troved sends the map data opened, so that every block can be mined.
    pub protection: bool,
    /// For the one adventure world of a zone level, that level: 0 (Novice) to [`MAX_TIER`]
    /// (Uber 12). `None` for every other world.
    pub tier: Option<u8>,
    /// For a world of a tier, the version of the built-in recipe it was made with
    /// ([`Worlds::regenerate`] changes it), so that it stays the same world after an upgrade.
    pub recipe: Option<u32>,
}

/// The highest tier, the zone level of Uber 12 (trove-world's zone levels).
pub const MAX_TIER: u8 = 15;

/// Parameters for [`Worlds::create`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWorld {
    /// Unique, non-empty name.
    pub name: String,
    /// What the world is for.
    pub kind: WorldKind,
    /// Generation seed.
    pub seed: Option<i64>,
    /// Content/worldgen profile identifier.
    pub profile_id: Option<String>,
    /// The tier of an adventure world of a tier ([`World::tier`]), with [`NewWorld::recipe`].
    pub tier: Option<u8>,
    /// The recipe version of a world of a tier ([`World::recipe`]).
    pub recipe: Option<u32>,
}

impl NewWorld {
    /// A world with no seed, no profile id and no tier.
    pub fn new(name: impl Into<String>, kind: WorldKind) -> Self {
        Self {
            name: name.into(),
            kind,
            seed: None,
            profile_id: None,
            tier: None,
            recipe: None,
        }
    }
}

/// An axis-aligned box in block coordinates with inclusive bounds on every axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Aabb {
    min: [i32; 3],
    max: [i32; 3],
}

/// Returned by [`Aabb::new`] when a minimum exceeds the matching maximum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("box minimum {min:?} exceeds maximum {max:?} on at least one axis")]
pub struct InvalidAabb {
    /// Requested minimum corner.
    pub min: [i32; 3],
    /// Requested maximum corner.
    pub max: [i32; 3],
}

impl Aabb {
    /// A box from its minimum and maximum corners (both inclusive).
    pub fn new(min: [i32; 3], max: [i32; 3]) -> Result<Self, InvalidAabb> {
        if (0..3).all(|axis| min[axis] <= max[axis]) {
            Ok(Self { min, max })
        } else {
            Err(InvalidAabb { min, max })
        }
    }

    /// The smallest box containing both corners, in any order.
    pub fn from_corners(a: [i32; 3], b: [i32; 3]) -> Self {
        Self {
            min: [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])],
            max: [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])],
        }
    }

    /// Minimum corner (inclusive).
    pub fn min(&self) -> [i32; 3] {
        self.min
    }

    /// Maximum corner (inclusive).
    pub fn max(&self) -> [i32; 3] {
        self.max
    }

    /// Whether the block at `(x, y, z)` lies inside the box, bounds included.
    pub fn contains(&self, x: i32, y: i32, z: i32) -> bool {
        let point = [x, y, z];
        (0..3).all(|axis| self.min[axis] <= point[axis] && point[axis] <= self.max[axis])
    }

    /// Whether the boxes share at least one block (touching faces count).
    pub fn intersects(&self, other: &Aabb) -> bool {
        (0..3).all(|axis| self.min[axis] <= other.max[axis] && other.min[axis] <= self.max[axis])
    }
}

impl fmt::Display for Aabb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [x0, y0, z0] = self.min;
        let [x1, y1, z1] = self.max;
        write!(f, "({x0},{y0},{z0})..=({x1},{y1},{z1})")
    }
}

/// What [`Worlds::reset`] discarded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldReset {
    /// Edited chunks.
    pub chunks: usize,
    /// Placed objects.
    pub objects: usize,
}

/// A non-editable region of a world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtectedArea {
    /// Area id.
    pub id: AreaId,
    /// World the area belongs to.
    pub world_id: WorldId,
    /// Protected blocks (inclusive).
    pub bounds: Aabb,
    /// Admin label, e.g. `hub centre`.
    pub label: Option<String>,
    /// When the area was defined.
    pub created_at: OffsetDateTime,
}

const WORLD_COLUMNS: &str =
    "id, name, kind, seed, profile_id, created_at, pvp, protection, tier, recipe";
const AREA_COLUMNS: &str =
    "id, world_id, min_x, min_y, min_z, max_x, max_y, max_z, label, created_at";

fn world_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<World> {
    Ok(World {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        seed: row.get(3)?,
        profile_id: row.get(4)?,
        created_at: row.get::<_, Ts>(5)?.0,
        pvp: row.get(6)?,
        protection: row.get(7)?,
        tier: row.get(8)?,
        recipe: row.get(9)?,
    })
}

fn area_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProtectedArea> {
    let min = [row.get(2)?, row.get(3)?, row.get(4)?];
    let max = [row.get(5)?, row.get(6)?, row.get(7)?];
    let bounds = Aabb::new(min, max).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Integer, Box::new(err))
    })?;
    Ok(ProtectedArea {
        id: row.get(0)?,
        world_id: row.get(1)?,
        bounds,
        label: row.get(8)?,
        created_at: row.get::<_, Ts>(9)?.0,
    })
}

fn get_world(conn: &Connection, id: WorldId) -> Result<Option<World>> {
    Ok(conn
        .query_row(
            &format!("SELECT {WORLD_COLUMNS} FROM worlds WHERE id = ?1"),
            [id],
            world_from_row,
        )
        .optional()?)
}

/// Loads a world that must exist.
pub(crate) fn load_world(conn: &Connection, id: WorldId) -> Result<World> {
    get_world(conn, id)?.ok_or(StoreError::WorldNotFound(id))
}

fn get_area(conn: &Connection, id: AreaId) -> Result<Option<ProtectedArea>> {
    Ok(conn
        .query_row(
            &format!("SELECT {AREA_COLUMNS} FROM protected_areas WHERE id = ?1"),
            [id],
            area_from_row,
        )
        .optional()?)
}

fn area_note(area_id: AreaId, bounds: &Aabb, label: Option<&str>) -> String {
    match label {
        Some(label) => format!("area {area_id} {bounds} {label:?}"),
        None => format!("area {area_id} {bounds}"),
    }
}

/// World and protected-area operations; obtained from [`Store::worlds`].
pub struct Worlds<'s> {
    pub(crate) store: &'s mut Store,
}

impl Worlds<'_> {
    /// Creates a world. Audited as `world.create`.
    pub fn create(&mut self, actor: Actor, world: &NewWorld) -> Result<World> {
        // The name is logged as is, so control characters (newlines, NUL) are refused too.
        if world.name.trim().is_empty()
            || world.name.trim() != world.name
            || world.name.chars().any(char::is_control)
        {
            return Err(StoreError::InvalidInput(
                "world name must be non-empty, without surrounding whitespace or control characters"
                    .into(),
            ));
        }
        match (world.tier, world.recipe) {
            (None, None) => {}
            (Some(tier), Some(recipe)) => {
                if world.kind != WorldKind::Adventure || tier > MAX_TIER || recipe == 0 {
                    return Err(StoreError::InvalidInput(format!(
                        "a tier is 0 to {MAX_TIER}, of an adventure world, with a recipe version from 1"
                    )));
                }
            }
            _ => {
                return Err(StoreError::InvalidInput(
                    "a world of a tier has a recipe version, and only it has one".into(),
                ));
            }
        }
        let tx = self.store.conn.transaction()?;
        let taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM worlds WHERE name = ?1)",
            [&world.name],
            |row| row.get(0),
        )?;
        if taken {
            return Err(StoreError::WorldNameTaken(world.name.clone()));
        }
        if let Some(tier) = world.tier {
            let tier_taken: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM worlds WHERE tier = ?1)",
                [tier],
                |row| row.get(0),
            )?;
            if tier_taken {
                return Err(StoreError::TierTaken(tier));
            }
        }
        tx.execute(
            "INSERT INTO worlds (name, kind, seed, profile_id, created_at, tier, recipe) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                world.name,
                world.kind,
                world.seed,
                world.profile_id,
                Ts(ts::now()),
                world.tier,
                world.recipe
            ],
        )?;
        let id = WorldId(tx.last_insert_rowid());
        let note = match world.tier {
            Some(tier) => format!("{} {:?} of tier {tier}", world.kind, world.name),
            None => format!("{} {:?}", world.kind, world.name),
        };
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: "world.create",
                target: Some(&id.audit_target()),
                note: Some(&note),
                ..AuditRecord::default()
            },
        )?;
        let created = load_world(&tx, id)?;
        tx.commit()?;
        info!(world = %id, name = %created.name, kind = %created.kind, %actor, "world created");
        Ok(created)
    }

    /// Every world, ordered by id.
    pub fn list(&self) -> Result<Vec<World>> {
        let mut stmt = self
            .store
            .conn
            .prepare(&format!("SELECT {WORLD_COLUMNS} FROM worlds ORDER BY id"))?;
        Ok(stmt
            .query_map([], world_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The world with this id, if any.
    pub fn get(&self, id: WorldId) -> Result<Option<World>> {
        get_world(&self.store.conn, id)
    }

    /// The adventure world of `tier`, if one was made ([`World::tier`]).
    pub fn by_tier(&self, tier: u8) -> Result<Option<World>> {
        Ok(self
            .store
            .conn
            .query_row(
                &format!("SELECT {WORLD_COLUMNS} FROM worlds WHERE tier = ?1"),
                [tier],
                world_from_row,
            )
            .optional()?)
    }

    /// The world with this name, if any.
    pub fn get_by_name(&self, name: &str) -> Result<Option<World>> {
        Ok(self
            .store
            .conn
            .query_row(
                &format!("SELECT {WORLD_COLUMNS} FROM worlds WHERE name = ?1"),
                [name],
                world_from_row,
            )
            .optional()?)
    }

    /// Discards every block edit of the world (its chunk edits) and every placed object;
    /// protected areas stay. Returns how many of each went. Audited as `world.reset`.
    pub fn reset(&mut self, actor: Actor, world: WorldId) -> Result<WorldReset> {
        let tx = self.store.conn.transaction()?;
        load_world(&tx, world)?;
        let chunks = tx.execute("DELETE FROM chunk_edits WHERE world_id = ?1", [world])?;
        let objects = tx.execute("DELETE FROM placed_objects WHERE world_id = ?1", [world])?;
        let removed = WorldReset { chunks, objects };
        let note = format!("{chunks} edited chunk(s) and {objects} placed object(s) discarded");
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: "world.reset",
                target: Some(&world.audit_target()),
                note: Some(&note),
                ..AuditRecord::default()
            },
        )?;
        tx.commit()?;
        info!(world = %world, chunks, objects, %actor, "world reset");
        Ok(removed)
    }

    /// Makes `world` anew from `seed`, and a world of a tier from the recipe version `recipe` too:
    /// every block edit and placed object goes, as [`Worlds::reset`] discards them, since they
    /// stood on the ground of the old seed; protected areas stay. Returns what went. Audited as
    /// `world.regenerate`. A world of a tier needs a recipe version and no other world takes one.
    pub fn regenerate(
        &mut self,
        actor: Actor,
        world: WorldId,
        seed: i64,
        recipe: Option<u32>,
    ) -> Result<WorldReset> {
        let tx = self.store.conn.transaction()?;
        let row = load_world(&tx, world)?;
        match (row.tier, recipe) {
            (Some(_), Some(version)) if version >= 1 => {}
            (None, None) => {}
            _ => {
                return Err(StoreError::InvalidInput(
                    "a world of a tier is made anew with a recipe version from 1, and only it"
                        .into(),
                ));
            }
        }
        tx.execute(
            "UPDATE worlds SET seed = ?1, recipe = ?2 WHERE id = ?3",
            params![seed, recipe, world],
        )?;
        let chunks = tx.execute("DELETE FROM chunk_edits WHERE world_id = ?1", [world])?;
        let objects = tx.execute("DELETE FROM placed_objects WHERE world_id = ?1", [world])?;
        let note = match recipe {
            Some(version) => format!(
                "a new seed, recipe {version}; {chunks} edited chunk(s) and {objects} placed object(s) discarded"
            ),
            None => format!(
                "a new seed; {chunks} edited chunk(s) and {objects} placed object(s) discarded"
            ),
        };
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: "world.regenerate",
                target: Some(&world.audit_target()),
                note: Some(&note),
                ..AuditRecord::default()
            },
        )?;
        tx.commit()?;
        info!(world = %world, chunks, objects, %actor, "world regenerated");
        Ok(WorldReset { chunks, objects })
    }

    /// Turns PvP on or off for `world`, with `note` in the audit row (who asked, for a chat command
    /// the server carries out). Returns whether it changed; an unchanged switch writes no audit
    /// row. Audited as `world.pvp`.
    pub fn set_pvp(
        &mut self,
        actor: Actor,
        world: WorldId,
        on: bool,
        note: Option<&str>,
    ) -> Result<bool> {
        let tx = self.store.conn.transaction()?;
        if load_world(&tx, world)?.pvp == on {
            return Ok(false);
        }
        tx.execute(
            "UPDATE worlds SET pvp = ?1 WHERE id = ?2",
            params![on, world],
        )?;
        let state = if on { "pvp on" } else { "pvp off" };
        let note = note.map_or_else(|| state.to_owned(), |note| format!("{state}; {note}"));
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: "world.pvp",
                target: Some(&world.audit_target()),
                note: Some(&note),
                ..AuditRecord::default()
            },
        )?;
        tx.commit()?;
        info!(world = %world, on, %actor, "world PvP switched");
        Ok(true)
    }

    /// Turns the official protection of `world` on or off ([`World::protection`]), with `note` in
    /// the audit row (who asked, for a chat command the server carries out). Returns whether it
    /// changed; an unchanged switch writes no audit row. Audited as `world.protection`.
    pub fn set_protection(
        &mut self,
        actor: Actor,
        world: WorldId,
        on: bool,
        note: Option<&str>,
    ) -> Result<bool> {
        let tx = self.store.conn.transaction()?;
        if load_world(&tx, world)?.protection == on {
            return Ok(false);
        }
        tx.execute(
            "UPDATE worlds SET protection = ?1 WHERE id = ?2",
            params![on, world],
        )?;
        let state = if on {
            "protection on"
        } else {
            "protection off"
        };
        let note = note.map_or_else(|| state.to_owned(), |note| format!("{state}; {note}"));
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: "world.protection",
                target: Some(&world.audit_target()),
                note: Some(&note),
                ..AuditRecord::default()
            },
        )?;
        tx.commit()?;
        info!(world = %world, on, %actor, "world protection switched");
        Ok(true)
    }

    /// Defines a protected area. Audited as `world.protect`.
    pub fn protect(
        &mut self,
        actor: Actor,
        world: WorldId,
        bounds: Aabb,
        label: Option<&str>,
    ) -> Result<AreaId> {
        let tx = self.store.conn.transaction()?;
        load_world(&tx, world)?;
        let [min_x, min_y, min_z] = bounds.min();
        let [max_x, max_y, max_z] = bounds.max();
        tx.execute(
            "INSERT INTO protected_areas (world_id, min_x, min_y, min_z, max_x, max_y, max_z, label, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![world, min_x, min_y, min_z, max_x, max_y, max_z, label, Ts(ts::now())],
        )?;
        let area = AreaId(tx.last_insert_rowid());
        let note = area_note(area, &bounds, label);
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: "world.protect",
                target: Some(&world.audit_target()),
                note: Some(&note),
                ..AuditRecord::default()
            },
        )?;
        tx.commit()?;
        info!(world = %world, area = %area, %bounds, %actor, "protected area defined");
        Ok(area)
    }

    /// Removes a protected area and returns it. Audited as `world.unprotect`.
    pub fn unprotect(&mut self, actor: Actor, area: AreaId) -> Result<ProtectedArea> {
        let tx = self.store.conn.transaction()?;
        let removed = get_area(&tx, area)?.ok_or(StoreError::AreaNotFound(area))?;
        tx.execute("DELETE FROM protected_areas WHERE id = ?1", [area])?;
        let note = area_note(area, &removed.bounds, removed.label.as_deref());
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: "world.unprotect",
                target: Some(&removed.world_id.audit_target()),
                note: Some(&note),
                ..AuditRecord::default()
            },
        )?;
        tx.commit()?;
        info!(world = %removed.world_id, area = %area, %actor, "protected area removed");
        Ok(removed)
    }

    /// Protected areas of a world, ordered by id.
    pub fn protected_areas(&self, world: WorldId) -> Result<Vec<ProtectedArea>> {
        load_world(&self.store.conn, world)?;
        let mut stmt = self.store.conn.prepare(&format!(
            "SELECT {AREA_COLUMNS} FROM protected_areas WHERE world_id = ?1 ORDER BY id"
        ))?;
        Ok(stmt
            .query_map([world], area_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Whether the block at `(x, y, z)` lies inside any protected area of the world.
    pub fn is_protected(&self, world: WorldId, x: i32, y: i32, z: i32) -> Result<bool> {
        load_world(&self.store.conn, world)?;
        Ok(self.store.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM protected_areas WHERE world_id = ?1
                 AND ?2 BETWEEN min_x AND max_x AND ?3 BETWEEN min_y AND max_y AND ?4 BETWEEN min_z AND max_z)",
            params![world, x, y, z],
            |row| row.get(0),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_rejects_inverted_boxes() {
        assert!(Aabb::new([0, 0, 0], [0, 0, 0]).is_ok());
        assert_eq!(
            Aabb::new([1, 0, 0], [0, 5, 5]),
            Err(InvalidAabb {
                min: [1, 0, 0],
                max: [0, 5, 5]
            })
        );
        assert!(Aabb::new([0, 6, 0], [5, 5, 5]).is_err());
        assert!(Aabb::new([0, 0, 6], [5, 5, 5]).is_err());
    }

    #[test]
    fn from_corners_normalises() {
        let aabb = Aabb::from_corners([10, -2, 3], [-1, 4, 3]);
        assert_eq!(aabb.min(), [-1, -2, 3]);
        assert_eq!(aabb.max(), [10, 4, 3]);
    }

    #[test]
    fn contains_is_inclusive_on_every_face() {
        let aabb = Aabb::new([-5, 0, 10], [5, 3, 20]).unwrap();
        for (x, y, z) in [(-5, 0, 10), (5, 3, 20), (0, 1, 15), (-5, 3, 20), (5, 0, 10)] {
            assert!(aabb.contains(x, y, z), "({x},{y},{z}) should be inside");
        }
        for (x, y, z) in [
            (-6, 0, 10),
            (6, 0, 10),
            (0, -1, 15),
            (0, 4, 15),
            (0, 1, 9),
            (0, 1, 21),
        ] {
            assert!(!aabb.contains(x, y, z), "({x},{y},{z}) should be outside");
        }
        let point = Aabb::new([7, 7, 7], [7, 7, 7]).unwrap();
        assert!(point.contains(7, 7, 7));
        assert!(!point.contains(7, 7, 8));
    }

    #[test]
    fn intersects_counts_touching_faces() {
        let a = Aabb::new([0, 0, 0], [10, 10, 10]).unwrap();
        let touching = Aabb::new([10, 0, 0], [20, 10, 10]).unwrap();
        let apart = Aabb::new([11, 0, 0], [20, 10, 10]).unwrap();
        let inside = Aabb::new([2, 2, 2], [3, 3, 3]).unwrap();
        let apart_on_z = Aabb::new([0, 0, 11], [10, 10, 12]).unwrap();
        assert!(a.intersects(&touching) && touching.intersects(&a));
        assert!(!a.intersects(&apart) && !apart.intersects(&a));
        assert!(a.intersects(&inside) && inside.intersects(&a));
        assert!(!a.intersects(&apart_on_z));
    }

    #[test]
    fn display_shows_inclusive_range() {
        let aabb = Aabb::new([-1, 0, 1], [2, 3, 4]).unwrap();
        assert_eq!(aabb.to_string(), "(-1,0,1)..=(2,3,4)");
    }
}
