//! Placed objects: decorations, crafting stations and the other placeables that are entities
//! rather than blocks.

use std::collections::HashMap;
use std::sync::Arc;

use libretrv_content::binfab;
use libretrv_content::blueprint::anchor_object_turns;
use libretrv_content::kiwi::Cell;
use libretrv_content::tables::PlaceableItems;
use libretrv_store::{
    AccountId, MAX_OBJECT_PATH, OBJECT_ROTATIONS, OBJECT_TILTS, ObjectId, PlacedObject,
};

use crate::block::BlockCatalog;
use crate::columns::material_cell;
use crate::error::RejectReason;
use crate::events::EntityId;
use crate::geom::BlockPos;

/// Most objects one world holds. A world's objects go to every player who enters it.
pub const MAX_WORLD_OBJECTS: usize = 4096;

/// Where an object's cell carries its quarter turns: wire bits 27 and 28, the building tool's
/// placement value (`FUN_14077f260`). They count as a blueprint anchor's do
/// ([`anchor_object_turns`]).
const ANCHOR_TURN_SHIFT: u32 = 27;

/// Where an object's cell carries its tilt: wire bits 24 to 26, the tool's rotation.
const ANCHOR_TILT_SHIFT: u32 = 24;

/// The bits of [`ANCHOR_TURN_SHIFT`] and [`ANCHOR_TILT_SHIFT`].
const ANCHOR_TOOL_MASK: u32 = 0b11 << ANCHOR_TURN_SHIFT | 0b111 << ANCHOR_TILT_SHIFT;

/// The cell bit of a used Delve Gateway, set beside its turns at the rush: data 0x08000000 at the
/// placement, 0x28000000 once its delve generates.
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
    /// wire is trvd's:).
    pub rotation: u8,
    /// How it hangs: 0 on a floor, 1 on the wall behind it.
    pub tilt: u8,
    /// The account that placed it; `None` for the server.
    pub owner: Option<AccountId>,
    /// The entity id it is shown with. It is drawn from the registry's counter the first time a
    /// player is shown it ([`crate::WorldEvent::ObjectPlaced`]), then the same while it stands.
    /// `None` until then. It is in memory only, so it is drawn again after a restart.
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
            tilt: object.tilt,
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
    /// How it hangs ([`ObjectView::tilt`]).
    pub tilt: u8,
}

/// Checks an object's prefab path, rotation and tilt as libretrv-store will ([`RejectReason::InvalidObject`]).
pub(crate) fn check_object(path: &str, rotation: u8, tilt: u8) -> Result<(), RejectReason> {
    let valid = !path.is_empty()
        && path.len() <= MAX_OBJECT_PATH
        && !path.chars().any(char::is_control)
        && rotation < OBJECT_ROTATIONS
        && tilt < OBJECT_TILTS;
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

/// What stands in the cell of an object ([`ObjectCatalog::anchor`], [`ObjectCatalog::record`]).
#[derive(Clone, Debug)]
struct Stand {
    /// Its item's material cell, unturned.
    cell: Cell,
    /// Its item's record, for an object the client draws from it.
    record: Option<Arc<[u8]>>,
}

/// Whether the client itself draws an object of the item record `record`, as the record's field 6
/// names (a decoration), or by its cell alone (a plant's empty record). A record that names an
/// entity in its field 0 or 2 is a station's or an NPC's, which stands only where the server
/// spawns that entity.
fn drawn(record: &[u8]) -> bool {
    let doc = binfab::parse_sections(record);
    (doc.sections.first()).is_some_and(|names| names.get(0).is_none() && names.get(2).is_none())
}

/// Which held items place objects, and what from.
#[derive(Clone, Debug, Default)]
pub struct ObjectCatalog {
    /// ASCII-lowercased item path to the item.
    by_item: HashMap<String, ObjectItem>,
    /// ASCII-lowercased spawn path to what stands in its cell; the first of the items placing a
    /// spawn wins, in the items' order.
    stands: HashMap<String, Stand>,
}

impl ObjectCatalog {
    /// The object items among `items`: those that place no block of `blocks` and whose
    /// material is an anchor type or names a prefab. Each is spawned from
    /// `PlaceableItem::spawn_path`. It is kept only when `exists` says that prefab is in the
    /// install (it is given the path relative to `prefabs/`) and the path fits an object's.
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
            .filter(|item| check_object(item.spawn_path(), 0, 0).is_ok())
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
                let record = drawn(&item.record).then(|| Arc::from(item.record.as_slice()));
                let stand = Stand { cell, record };
                catalog.stands.entry(spawn).or_insert(stand);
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
            stands: HashMap::new(),
        }
    }

    /// The cell an object spawned from `spawn` holds, turned `rotation` quarter turns and hung by
    /// `tilt`: its item's material with the building tool's bits. `None` when no item with a
    /// material places it.
    #[must_use]
    pub fn anchor(&self, spawn: &str, rotation: u8, tilt: u8) -> Option<Cell> {
        let cell = self.stands.get(&spawn.to_ascii_lowercase())?.cell;
        let turns = u32::from(anchor_object_turns(rotation)) << ANCHOR_TURN_SHIFT;
        let tilt = u32::from(tilt % OBJECT_TILTS) << ANCHOR_TILT_SHIFT;
        Some(Cell {
            data: (cell.data & !ANCHOR_TOOL_MASK) | turns | tilt,
            ..cell
        })
    }

    /// The record the cell of an object spawned from `spawn` carries, `Some` for one the client
    /// draws from it: such an object is its cell alone, and no entity of the server's.
    #[must_use]
    pub fn record(&self, spawn: &str) -> Option<&Arc<[u8]>> {
        self.stands
            .get(&spawn.to_ascii_lowercase())?
            .record
            .as_ref()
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
            record: Vec::new(),
        }
    }

    #[test]
    fn object_items_place_no_block() {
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
        assert_eq!(check_object("placeable/deco/a", 3, 7), Ok(()));
        for (path, rotation, tilt) in [
            ("", 0, 0),
            ("placeable/deco/a", 4, 0),
            ("placeable/deco/a", 0, 8),
            ("a\u{7}", 0, 0),
            (&*"p".repeat(MAX_OBJECT_PATH + 1), 0, 0),
        ] {
            assert_eq!(
                check_object(path, rotation, tilt),
                Err(RejectReason::InvalidObject)
            );
        }
    }
}
