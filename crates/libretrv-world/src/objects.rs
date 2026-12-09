//! Placed objects: decorations, crafting stations and the other placeables that are entities
//! rather than blocks.
//!
//! An object stands on one block cell, which it occupies: no block may be placed there and no
//! other object, and an object is placed only on a cell that holds air ([`RejectReason::Occupied`];
//! the size of the object's model is not modelled). It names the prefab it is spawned from
//! ([`ObjectView::path`]; trvd picks it from the held item, [`ObjectCatalog`]), its turn about
//! the vertical axis in quarter turns, and the account that placed it, `None` for the server (a
//! stamp). Objects are written to libretrv-store when they are placed or removed, not batched like
//! block edits, and every instance loads its world's objects.
//!
//! [`ObjectCatalog`] is the content side: which held items place objects and what each one's
//! object is spawned from. The rule is docs/research/s9-map-columns.md section 14: an item places
//! an object when it places no block and its placement material is a blueprint anchor type or
//! names a prefab in its field 2; the object's prefab is the one field 2 names, else the item's
//! own ([`libretrv_content::tables::PlaceableItem::spawn_path`]).
//!
//! A player's object holds its cell as its item's material: the cell of the material's block type
//! and value, its quarter turns in wire bits 27 and 28 ([`ObjectCatalog::anchor`]). OBSERVED: every
//! station of the goldens' claim raise (24 of 24) came as such a cell under its spawn, kind 5 (the
//! client's "With Game Object") or 61 for the chests, as their items' materials say, with the
//! turn there; FACT: the client's building tool writes that word for a placement (`FUN_14077f260`),
//! and its block tool targets map cells alone (`FUN_140273530`), so an object stood on air is out
//! of its reach.

use std::collections::HashMap;

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::PlaceableItems;
use libretrv_store::{AccountId, MAX_OBJECT_PATH, OBJECT_ROTATIONS, ObjectId, PlacedObject};

use crate::block::BlockCatalog;
use crate::columns::material_cell;
use crate::error::RejectReason;
use crate::events::EntityId;
use crate::geom::BlockPos;

/// Most objects one world holds; ours (a world's objects go to every player who enters it).
pub const MAX_WORLD_OBJECTS: usize = 4096;

/// Where an object's cell carries its quarter turns: wire bits 27 and 28, the building tool's
/// placement value (FACT `FUN_14077f260`; docs/research/protocol-map/world.md section 2.1).
const ANCHOR_TURN_SHIFT: u32 = 27;

/// The bits of [`ANCHOR_TURN_SHIFT`].
const ANCHOR_TURN_MASK: u32 = 0b11 << ANCHOR_TURN_SHIFT;

/// The cell bit of a used Delve Gateway, set beside its turns at the rush: data 0x08000000 at the
/// placement, 0x28000000 once its delve generates (OBSERVED, hub-flow §3, 3 of 3).
pub(crate) const ANCHOR_USED: u32 = 1 << 29;

/// A placed object as the world shows it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ObjectView {
    /// libretrv-store's id.
    pub id: ObjectId,
    /// The prefab it is spawned from, relative to `prefabs/` without the extension.
    pub path: String,
    /// The block cell it stands on.
    pub cell: BlockPos,
    /// Quarter turns about the vertical axis, below [`OBJECT_ROTATIONS`] (what a turn means on the
    /// wire is trvd's: docs/research/s9-map-columns.md section 14).
    pub rotation: u8,
    /// The account that placed it; `None` for the server.
    pub owner: Option<AccountId>,
    /// The entity id it is shown with: drawn from the registry's counter the first time a player
    /// is shown it ([`crate::WorldEvent::ObjectPlaced`]), then the same while it stands; `None`
    /// until then, and in memory only, so it is drawn again after a restart.
    pub entity: Option<EntityId>,
}

impl ObjectView {
    /// Whether it is a fixture of a cornerstone (crate::cornerstone), which the store does not
    /// hold: its id is then the negative of its entity id.
    #[must_use]
    pub fn is_fixture(&self) -> bool {
        self.id.0 < 0
    }
}

impl From<PlacedObject> for ObjectView {
    fn from(object: PlacedObject) -> Self {
        let [x, y, z] = object.pos;
        Self {
            id: object.id,
            path: object.path,
            cell: BlockPos::new(x, y, z),
            rotation: object.rotation,
            owner: object.owner,
            entity: None,
        }
    }
}

/// An object to place for an admin ([`crate::Registry::admin_place_objects`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ObjectSpec {
    /// The prefab it is spawned from.
    pub path: String,
    /// The block cell it stands on.
    pub cell: BlockPos,
    /// Quarter turns about the vertical axis.
    pub rotation: u8,
}

/// Checks an object's prefab path and rotation as libretrv-store will ([`RejectReason::InvalidObject`]).
pub(crate) fn check_object(path: &str, rotation: u8) -> Result<(), RejectReason> {
    let valid = !path.is_empty()
        && path.len() <= MAX_OBJECT_PATH
        && !path.chars().any(char::is_control)
        && rotation < OBJECT_ROTATIONS;
    if valid {
        Ok(())
    } else {
        Err(RejectReason::InvalidObject)
    }
}

/// A held item that places an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectItem {
    /// The item's prefab path, as the install spells it.
    pub item: String,
    /// The prefab its object is spawned from.
    pub spawn: String,
}

/// Which held items place objects, and what from.
#[derive(Clone, Debug, Default)]
pub struct ObjectCatalog {
    /// ASCII-lowercased item path to the item.
    by_item: HashMap<String, ObjectItem>,
    /// ASCII-lowercased spawn path to its item's material cell, unturned (module docs); the
    /// first of the items placing a spawn wins, in the items' order.
    anchors: HashMap<String, Cell>,
}

impl ObjectCatalog {
    /// The object items among `items`: those that place no block of `blocks` and
    /// whose material is an anchor type or names a prefab, each spawned from
    /// `PlaceableItem::spawn_path`, kept only when `exists` says that prefab is in the install
    /// (it is given the path relative to `prefabs/`) and the path fits an object's.
    pub fn from_items(
        items: &PlaceableItems,
        blocks: &BlockCatalog,
        exists: impl Fn(&str) -> bool,
    ) -> Self {
        let objects: Vec<_> = items
            .items
            .iter()
            .filter(|item| item.material.is_anchor() || item.places.is_some())
            .filter(|item| blocks.item_block(&item.path).is_none())
            .filter(|item| check_object(item.spawn_path(), 0).is_ok())
            .filter(|item| exists(item.spawn_path()))
            .collect();
        let mut catalog = Self::from_pairs(
            objects
                .iter()
                .map(|i| (i.path.clone(), i.spawn_path().to_owned())),
        );
        for item in objects {
            if let Some(cell) = material_cell(item.material) {
                let spawn = item.spawn_path().to_ascii_lowercase();
                catalog.anchors.entry(spawn).or_insert(cell);
            }
        }
        catalog
    }

    /// A catalog of `(item path, spawn path)` pairs, for fixtures; the first of a path named
    /// twice wins.
    pub fn from_pairs(pairs: impl IntoIterator<Item = (String, String)>) -> Self {
        let mut by_item = HashMap::new();
        for (item, spawn) in pairs {
            by_item
                .entry(item.to_ascii_lowercase())
                .or_insert(ObjectItem { item, spawn });
        }
        Self {
            by_item,
            anchors: HashMap::new(),
        }
    }

    /// The cell a player's object spawned from `spawn` holds, turned `rotation` quarter turns
    /// (module docs): its item's material, the turns in wire bits 27 and 28. `None` when no item
    /// with a material places it.
    #[must_use]
    pub fn anchor(&self, spawn: &str, rotation: u8) -> Option<Cell> {
        let cell = self.anchors.get(&spawn.to_ascii_lowercase())?;
        let turns = u32::from(rotation % OBJECT_ROTATIONS) << ANCHOR_TURN_SHIFT;
        Some(Cell {
            data: (cell.data & !ANCHOR_TURN_MASK) | turns,
            ..*cell
        })
    }

    /// The object the held item at `path` places (ASCII case ignored), if it places one.
    pub fn item(&self, path: &str) -> Option<&ObjectItem> {
        self.by_item.get(&path.to_ascii_lowercase())
    }

    /// The item that places the object prefab `spawn` (ASCII case ignored), the first by its path
    /// when several do: [`ObjectCatalog::item`] the other way round, for a fixture that names no
    /// item ([`crate::cornerstone_file`]).
    pub fn placing(&self, spawn: &str) -> Option<&ObjectItem> {
        self.by_item
            .values()
            .filter(|item| item.spawn.eq_ignore_ascii_case(spawn))
            .min_by(|a, b| a.item.cmp(&b.item))
    }

    /// The object prefab `path` names (ASCII case ignored) as the install spells it, when some
    /// item places it: an admin may name the object or its item (`world.place_object`).
    pub fn spawned(&self, path: &str) -> Option<&str> {
        self.by_item
            .values()
            .map(|item| item.spawn.as_str())
            .find(|spawn| spawn.eq_ignore_ascii_case(path))
    }

    /// Number of object items.
    pub fn len(&self) -> usize {
        self.by_item.len()
    }

    /// Whether no item places an object.
    pub fn is_empty(&self) -> bool {
        self.by_item.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libretrv_content::tables::{PlaceableItem, PlacementMaterial};

    use crate::block::BlockKey;

    fn item(path: &str, block_type: i64, places: Option<&str>) -> PlaceableItem {
        PlaceableItem {
            path: path.into(),
            material: PlacementMaterial {
                block_type,
                flags: 0,
                value: 1,
            },
            places: places.map(str::to_owned),
        }
    }

    #[test]
    fn items_that_place_no_block_and_name_an_object_are_object_items() {
        let blocks = BlockCatalog::from_keys([BlockKey::with_material(
            "placeable/block/color/blue",
            PlacementMaterial {
                block_type: 24,
                flags: 0,
                value: 1,
            },
        )])
        .unwrap()
        .with_items(&PlaceableItems {
            items: vec![item("placeable/block/color/red", 24, None)],
        })
        .unwrap();
        let items = PlaceableItems {
            items: vec![
                // A crafting station: anchor type 5, a world entity.
                item(
                    "placeable/crafting/Forge",
                    5,
                    Some("placeable/crafting/forge_interactive"),
                ),
                // A decoration spawned from itself, and an anchor naming nothing.
                item("placeable/deco/plant", 4, Some("placeable/deco/plant")),
                item("placeable/block/smalldeco/stone", 34, None),
                // A trophy: no anchor type, but its material names a prefab.
                item("placeable/deco/trophy", 11, Some("placeable/deco/trophy")),
                // Blocks, and an object whose prefab the install lacks.
                item("placeable/block/color/blue", 4, None),
                item("placeable/block/color/red", 24, None),
                item("placeable/npc/ghost", 5, Some("npc/missing")),
                // A sign naming no path an object can have.
                item("placeable/sign/note", 7, Some("bad\nname")),
            ],
        };
        let catalog = ObjectCatalog::from_items(&items, &blocks, |path| path != "npc/missing");
        assert_eq!(catalog.len(), 4);
        let spawn = |path: &str| catalog.item(path).map(|item| item.spawn.as_str());
        assert_eq!(
            spawn("PLACEABLE/crafting/forge"),
            Some("placeable/crafting/forge_interactive")
        );
        assert_eq!(
            catalog.item("placeable/crafting/forge").unwrap().item,
            "placeable/crafting/Forge"
        );
        assert_eq!(spawn("placeable/deco/plant"), Some("placeable/deco/plant"));
        assert_eq!(
            spawn("placeable/block/smalldeco/stone"),
            Some("placeable/block/smalldeco/stone")
        );
        assert_eq!(
            spawn("placeable/deco/trophy"),
            Some("placeable/deco/trophy")
        );
        for not in [
            "placeable/block/color/blue",
            "placeable/block/color/red",
            "placeable/npc/ghost",
            "placeable/sign/note",
        ] {
            assert_eq!(spawn(not), None, "{not}");
        }
    }

    #[test]
    fn object_paths_and_rotations_are_checked() {
        assert_eq!(check_object("placeable/deco/a", 3), Ok(()));
        for (path, rotation) in [
            ("", 0),
            ("placeable/deco/a", 4),
            ("a\u{7}", 0),
            (&*"p".repeat(MAX_OBJECT_PATH + 1), 0),
        ] {
            assert_eq!(
                check_object(path, rotation),
                Err(RejectReason::InvalidObject)
            );
        }
    }
}
