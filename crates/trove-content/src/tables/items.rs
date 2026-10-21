//! Placeable items and their placement material: component 0x64 of the item prefabs under
//! `prefabs/placeable/`.
//!
//! OBSERVED on 103-455 (docs/research/s9-map-columns.md section 12): 6,790 item prefabs lie under
//! `prefabs/placeable/`, and 5,704 of them carry component 0x64, the placement component that
//! `SetPlacement`'s int 50 names (docs/research/s7-action-content.md section 2.3). Its sections are
//! an empty one and one whose field 0 is an object `{0: block type, 1: value, 2: {}, 3: flags}`,
//! the material the item places, in the same raw encoding as the block palette's fields 0, 2 and 1
//! ([`super::palette`]). Every one of the 329 palette entries has an item prefab at
//! `prefabs/<path>.binfab` with a 0x64 material, equal to the entry's own fields in 294 of 329;
//! the rest are the music notes and game-rule blocks whose path repeats in the palette (the prefab
//! names one of the variants) and the player signs, whose prefab leaves out a flags of 0.
//!
//! Most block items in a player's inventory are not palette entries: the S1 owner's own entity
//! names 9 `placeable/block/` paths and none is a palette path, and the material of the 7 with a
//! colour-block material matches no palette entry (OBSERVED, counts only). A server that places a
//! held block therefore takes the material from the item prefab, not from the palette.
//!
//! Materials of the blueprint anchor types ([`ANCHOR_TYPES`]) stand for placed objects (an entity
//! on an anchor voxel), not blocks: banners, NPC figures, decorations, crafting stations. Their
//! material's field 2, empty for blocks, is then the anchor's sub-message of the blueprints' entity
//! records and names the object's prefab ([`PlaceableItem::places`],
//! [`crate::blueprint::anchor_prefab`]; OBSERVED on 103-455, docs/research/s9-map-columns.md
//! section 14): the item itself for 3,048 of the 4,412 anchor items, another prefab (a world
//! entity such as `<item>_interactive`, or a creature) for 1,092, nothing for 272.

use crate::binfab::{self, Value};
use crate::{Error, Install};

/// Where placeable item prefabs live.
pub const PLACEABLE_PREFABS: &str = "prefabs/placeable/";

/// The item prefab component that places the item (`SetPlacement`'s component, 0x64 = id 50).
pub const PLACEMENT_COMPONENT: u64 = 0x64;

/// The voxel types that carry an entity in the blueprints (LOCAL, docs/research/p4-content-formats.md
/// section 2.7): an item with one of these materials places an object, not a block.
pub const ANCHOR_TYPES: [i64; 12] = [4, 5, 8, 34, 59, 66, 76, 94, 105, 121, 159, 174];

/// What a placeable item places: the fields of its component 0x64 material, zigzag-decoded, in the
/// block palette's terms (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
pub struct PlacementMaterial {
    /// The voxel block type (the palette's field 0; 24 placeable colour, 18 glass, ...).
    pub block_type: i64,
    /// The voxel `w` byte (the palette's field 1; 0 when the prefab leaves it out).
    pub flags: i64,
    /// A `0xRRGGBB` colour or a variant index (the palette's field 2).
    pub value: i64,
}

impl PlacementMaterial {
    /// The fields as the palette stores them (`PaletteEntry::raw`): zigzag varints of the block
    /// type, the flags and the value, in that order.
    #[must_use]
    pub fn raw(&self) -> [u64; 3] {
        [self.block_type, self.flags, self.value].map(crate::varint::zigzag)
    }

    /// Whether the material is a blueprint anchor type, so the item places an object
    /// ([`ANCHOR_TYPES`]).
    #[must_use]
    pub fn is_anchor(&self) -> bool {
        ANCHOR_TYPES.contains(&self.block_type)
    }
}

/// One placeable item prefab with a placement material.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PlaceableItem {
    /// The prefab path relative to `prefabs/`, without the extension, as a live entity names it
    /// (e.g. `placeable/block/color/blue_01`).
    pub path: String,
    /// What it places.
    pub material: PlacementMaterial,
    /// The prefab the material's field 2 names ([`crate::blueprint::anchor_prefab`]), as the
    /// file spells it: for an anchor item the placed object's prefab (module docs). `None` when
    /// field 2 names none, as for every block.
    pub places: Option<String>,
}

impl PlaceableItem {
    /// The prefab a placed object of this item is spawned from: [`PlaceableItem::places`], else
    /// the item's own path (docs/research/s9-map-columns.md section 14).
    #[must_use]
    pub fn spawn_path(&self) -> &str {
        self.places.as_deref().unwrap_or(&self.path)
    }
}

/// The placeable items of an install, sorted by path.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct PlaceableItems {
    /// The items, sorted by path (ASCII case ignored).
    pub items: Vec<PlaceableItem>,
}

impl PlaceableItems {
    /// Number of items.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The item at `path` (relative to `prefabs/`, no extension; ASCII case ignored).
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&PlaceableItem> {
        let folded = path.to_ascii_lowercase();
        self.items
            .binary_search_by(|item| item.path.to_ascii_lowercase().cmp(&folded))
            .ok()
            .and_then(|at| self.items.get(at))
    }
}

/// The placement material of an item prefab (a whole `.binfab` entity file): component 0x64's
/// object in field 0 of its first section that has one. `None` when the prefab does not parse or
/// places nothing. Absent fields of the object read as 0.
#[must_use]
pub fn placement_material(prefab: &[u8]) -> Option<PlacementMaterial> {
    placement(prefab).map(|(material, _)| material)
}

/// [`placement_material`] and the prefab its field 2 names ([`PlaceableItem::places`]).
#[must_use]
pub fn placement(prefab: &[u8]) -> Option<(PlacementMaterial, Option<String>)> {
    let entity = binfab::parse_entity(prefab).ok()?;
    let body = entity.component(PLACEMENT_COMPONENT)?;
    let doc = binfab::parse_sections(body);
    let material = doc
        .sections
        .iter()
        .find_map(|section| section.get(0).and_then(Value::as_object))?;
    let field = |n: u64| {
        material
            .get(n)
            .and_then(Value::as_zigzag)
            .unwrap_or_default()
    };
    let places = material
        .get(2)
        .and_then(Value::as_object)
        .and_then(crate::blueprint::anchor_prefab)
        .map(str::to_owned);
    Some((
        PlacementMaterial {
            block_type: field(0),
            flags: field(3),
            value: field(1),
        },
        places,
    ))
}

/// Reads every item prefab under [`PLACEABLE_PREFABS`] with a placement material (about 30 ms on
/// 103-455). Prefabs that do not parse or place nothing are skipped.
///
/// # Errors
///
/// [`Error`] when an archive entry cannot be read.
pub fn load_placeable_items(install: &Install) -> Result<PlaceableItems, Error> {
    let mut items = Vec::new();
    for entry in install.entries(&format!("{PLACEABLE_PREFABS}**.binfab"))? {
        let Some(path) = entry
            .path()
            .strip_prefix("prefabs/")
            .and_then(|path| path.strip_suffix(".binfab"))
        else {
            continue;
        };
        let data = install.read_entry(entry)?;
        if let Some((material, places)) = placement(&data) {
            items.push(PlaceableItem {
                path: path.to_owned(),
                material,
                places,
            });
        }
    }
    items.sort_by_key(|item| item.path.to_ascii_lowercase());
    items.dedup_by(|a, b| a.path.eq_ignore_ascii_case(&b.path));
    Ok(PlaceableItems { items })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::varint::write_uleb;

    /// An item prefab like `placeable/block/color/blue_01` (103-455: 0x64 body
    /// `1e 2e 00 30 10 f0 58 ae 02 1e 30 00 1e 30 02 40 00 50 00 1e`): components 0 and 0x64, the
    /// latter an empty section and one whose field 0 is the material `{0: t, 1: v, 2: {}, 3: f}`.
    fn prefab(material: Option<(u64, u64, Option<u64>)>) -> Vec<u8> {
        prefab_placing(material, &[])
    }

    /// [`prefab`] whose material's field 2 holds `places` (fields of the anchor sub-message).
    fn prefab_placing(material: Option<(u64, u64, Option<u64>)>, places: &[u8]) -> Vec<u8> {
        let mut components = Vec::new();
        // Component 0: {0: "", 2: 4}.
        let zero = [0x08, 0x00, 0x20, 0x04, 0x1E];
        components.push(0x00);
        components.push(zero.len() as u8);
        components.extend(zero);
        if let Some((t, v, f)) = material {
            let mut body = vec![0x1E, 0x2E];
            for (token, value) in [(0x00, t), (0x10, v)] {
                body.push(token);
                write_uleb(value, &mut body);
            }
            body.extend([0xAE, 0x02]);
            body.extend(places);
            body.push(0x1E);
            if let Some(f) = f {
                body.push(0x30);
                write_uleb(f, &mut body);
            }
            body.extend([0x1E, 0x30, 0x02, 0x40, 0x00, 0x50, 0x00, 0x1E]);
            components.push(0x64);
            components.push(body.len() as u8);
            components.extend(body);
        }
        let mut out = vec![0x36, 0x00];
        write_uleb(components.len() as u64, &mut out);
        out.extend(components);
        out
    }

    #[test]
    fn reads_the_material_of_component_0x64() {
        let blue = placement_material(&prefab(Some((48, 11376, Some(0))))).expect("material");
        assert_eq!(
            blue,
            PlacementMaterial {
                block_type: 24,
                flags: 0,
                value: 0x1638
            }
        );
        assert_eq!(blue.raw(), [48, 0, 11376]);
        assert!(!blue.is_anchor());
        // Glass with flags 3, and a sign without the flags field.
        let glass = placement_material(&prefab(Some((36, 5_928_740, Some(6))))).unwrap();
        assert_eq!((glass.block_type, glass.flags), (18, 3));
        let sign = placement_material(&prefab(Some((14, 2, None)))).unwrap();
        assert_eq!((sign.block_type, sign.flags, sign.value), (7, 0, 1));
        let banner = placement_material(&prefab(Some((10, 0, None)))).unwrap();
        assert!(banner.is_anchor(), "type 5 places an object");
    }

    #[test]
    fn an_anchor_material_names_the_placed_object() {
        // A decoration: field 6 names the item itself.
        let deco = b"\x68\x11placeable/deco/xy";
        let (material, places) = placement(&prefab_placing(Some((8, 0, None)), deco)).unwrap();
        assert!(material.is_anchor());
        assert_eq!(places.as_deref(), Some("placeable/deco/xy"));
        // A crafting station: field 0 a world entity, field 1 a NaN f64, field 2 empty.
        let mut station = b"\x08\x11forge_interactive".to_vec();
        station.push(0x16);
        station.extend(f64::NAN.to_le_bytes());
        station.extend([0x28, 0x00]);
        let (material, places) = placement(&prefab_placing(Some((10, 0, None)), &station)).unwrap();
        assert_eq!(material.block_type, 5);
        assert_eq!(places.as_deref(), Some("forge_interactive"));
        // A block names nothing, and an item without one is spawned from its own path.
        let (_, places) = placement(&prefab(Some((48, 11376, Some(0))))).unwrap();
        assert_eq!(places, None);
        let item = |places: Option<&str>| PlaceableItem {
            path: "placeable/deco/xy".into(),
            material,
            places: places.map(str::to_owned),
        };
        assert_eq!(item(None).spawn_path(), "placeable/deco/xy");
        assert_eq!(
            item(Some("forge_interactive")).spawn_path(),
            "forge_interactive"
        );
    }

    #[test]
    fn prefabs_without_a_material_place_nothing() {
        assert_eq!(placement_material(&prefab(None)), None);
        assert_eq!(placement_material(&[]), None);
        assert_eq!(placement_material(&[0x36, 0x00, 0x05, 0x00]), None);
    }

    #[test]
    fn lookups_ignore_case() {
        let item = |path: &str| PlaceableItem {
            path: path.into(),
            material: PlacementMaterial {
                block_type: 24,
                flags: 0,
                value: 1,
            },
            places: None,
        };
        let items = PlaceableItems {
            items: vec![
                item("placeable/block/color/a"),
                item("placeable/block/Color/b"),
                item("placeable/block/glass/c"),
            ],
        };
        assert_eq!(
            items
                .get("Placeable/Block/Color/B")
                .map(|i| i.path.as_str()),
            Some("placeable/block/Color/b")
        );
        assert!(items.get("placeable/block/color/z").is_none());
        assert_eq!(items.len(), 3);
    }
}
