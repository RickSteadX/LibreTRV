//! What a player's gear looks like on its model, and the styles over it
//! (docs/research/gear-items.md sections 3 and 4): the rig's parts (0x50 field 1), the head's
//! hat and face (0xDC), the face a helmet hides (0x84 field 2) and the styles (0x1B6).
//!
//! | What | How | Basis |
//! |---|---|---|
//! | the gear's parts | the bound weapon, hat and face of the active class: for each entry of the class file's field 9 of the item's type, a part at the entry's attach point (`AP_hat` for a hat, `AP_face` for a face) with the item's blueprint, the entry's field 3 as the part's field 4 for a weapon, and for a hat or face the head's scale as its field 3; when the entry names an effects point, the item's effects (0x100 field 9) in the part at that point, which holds no blueprint when it is another one | FACT `FUN_1407c0850`, `FUN_1407c0c20`, `FUN_14077d800`, `FUN_14077d8b0`, `FUN_14077dec0`; OBSERVED in the goldens' players |
//! | the keys | each attach point the class file names, part or effects, at its own key in file order (the knight's `AP_r_prop` 0 and `AP_hat` 1, the gunslinger's `prop_r_JNT`, `VFX_weapon_r`, `prop_l_JNT`, `VFX_weapon_l` 0 to 3 and `AP_hat` 4), then the skin's parts; a piece put on later goes back to its point's key | OBSERVED: the official rigs at an entry held the gear's parts first in that order, then the skin; ours that a part keeps one key while its point is used (below) |
//! | the head | field 8 the hat's blueprint and field 9 the face's while each shows, field 0 the bits a hat (1) or helmet (2) and a face (4) set, field 7 the active class (OBSERVED 190 of 190 arrivals, 103-473) | FACT `FUN_1407c3d70`, `FUN_140667e80`; OBSERVED (field 8 the hat part's blueprint in 237 of 237 stranger entities with a hat part) |
//! | the helmet | a hat whose appearance is a `Helmet` hides the face: 0x84 field 2's element of the face gets 8, and the face has no part and no head field | FACT `FUN_1407c3fb0`, `FUN_1407c1db0`; OBSERVED 0x8 at the face of all 170 player entities whose face item had no part |
//! | the fishing pole | while its player fishes, a part of the pole's model at `AP_pole` after every other part, its weapon hidden ([`POLE_HIDES_WEAPON`]) | FACT `FUN_1406d36c0`, `FUN_1406d3b20`; OBSERVED on an observer: the pole's part in, the weapon's out, and back at the reset |
//! | hidden slots | a slot whose 0x84 field 2 element has any of the low 17 bits shows nothing: the weapon while its player rides, glides, builds or is dead, the reasons its client sets (`crate::world::actions`) | FACT `FUN_1407c0850`; OBSERVED: the weapon's parts went with every mount and came back with the dismount |
//! | the head in a polymorph | f4 true while a polymorph with s1 f5 holds, so that the client draws no head, hair and eyes: it draws them at `AP_head`, or at the model's root on a skeleton without one, unless f4 is set (FACT `FUN_14026fc10`, `FUN_1404edf10`); the official start sets it on the authority alone, so every client learns it from the server (FACT `FUN_14072afc0`, `FUN_140668160`) | FACT; the update's form ours |
//! | the class's own head | the Lunar Lancer's fox head and the Revenant's none (`empty` head and eyes, `C_P_hair_bald`): the race the install's head catalogue gives the class (`libretrv_content::tables::class_heads`), in f5 at the class and in f6 while the class is active, from the entry on and in every state; the client never sets it (the authority does, at the class's first activation) | FACT 103-475 `0x140697b60` from the class change `0x140674561`, on role 0 alone; OBSERVED f5[11] the fox head in the official profile |
//! | the barbershop's head | 0xDC f5, a `HeadState` per class at its wire number, and f6 the active class's: f0 the head, f1 the hair and f2 the eyes' models, f3 the eyes' and f4 the hair's colour, f7 the race, as its preview chose them over the class's own head ([`CustomHead`]); a class with neither leaves its element empty, the client's default head | OBSERVED (na 08:52: `ApplyPreview` answered with f5[5] and f6 holding the hair model, the hair's colour and the race); the head and eye fields INFERRED (the capture masked those names) |
//! | a `HeadState` written | every field, the client's default where nothing chose one ([`CustomHead::state`]): the client reads one into the state it holds, so a field left out would keep the last class's | FACT the `HeadState` constructor `0x140696a00`, the objectarray reader (docs/research/protocol-map/encoding.md section 3.1); OBSERVED all 18 elements and f6 written whole in the official profile |
//! | a hat on a bald head | the hat's part has field 4 = 4 while the active class's hair is `C_P_hair_bald`, unless the hat is a helmet ([`BALD_HAIR`]) | FACT 103-475 `0x1407f45d0` |
//! | a style | the name in 0x1B6 at the class and the item's type; the item then shows the style's blueprint, name and description, and the part follows; the stats stay | FACT `FUN_1406cda20`, `FUN_1406cca10`; OBSERVED (items section 3.4) |
//! | the styles there are | every appearance of the install's loot pools (`prefabs/loot/<item type>`), by its blueprint, a banner's by its prefab, each of its pool's item type; an appearance without a type takes its item type's | FACT `FUN_1407d4c00`, `FUN_1407d4990`, `FUN_1407d5510` |
//!
//! A change of the look goes as the deltas the official server sent (items section 3.4): a part
//! added or replaced is a map entry inserted at its key with the fields that are not the client's
//! defaults (op 1), a part gone is removed (op 3), and the map's count is its size after; the
//! head's changed fields, its mode with any change of the hat or the face (OBSERVED na), and the
//! face's hide element; a style, its class's element with the changed names alone (OBSERVED na). A rig of another skeleton (a class switch)
//! goes whole. ([`Look::delta`].)
//!
//! Ours: a part that goes and comes back (an unequip and an equip, a mount and a dismount) takes
//! its point's key again, where the official server took the highest key plus one
//! (`FUN_14077db70`; OBSERVED); the client reads the keys only as the map's keys. A class's own
//! head shows from its first look on, where the official authority gives it at the class's first
//! activation and keeps it after; its race is the catalogue's key, where the authority writes the
//! English name (`Lunar Lancer`, `Headless`), which the client draws nothing from.

use std::collections::BTreeMap;

use libretrv_content::Install;
use libretrv_content::tables::{
    self, Appearance, AttachPoint, ItemCatalog, appearance_type, item_type, slot_type,
};
use libretrv_entity::{Body, BuildError, Delta, Obj, Val};
use libretrv_world::inventory::{
    CLASS_COUNT, CLASS_SLOTS, ContainerKind, Item, ItemData, class_slot,
};

use super::PlayerProfile;
use crate::protocol::LookDelta;
pub use crate::protocol::Restyle;

/// The head, component 0xDC.
pub(crate) const HEAD: u64 = 0xdc;
/// The rig, component 0x50.
pub(crate) const RIG: u64 = 0x50;
/// The styles, component 0x1B6 (`EquipmentAppearanceUser`).
pub(crate) const STYLES: u64 = 0x1b6;
/// The entries of a class's styles (0x1B6 field 0's element, field 0): one per item type (FACT:
/// the authority writes the style at its item type, `FUN_1406cda20`; OBSERVED 31 in every
/// player's).
pub const STYLE_SLOTS: usize = 31;
/// The hide bits of an equipment slot that keep its look off (FACT, `FUN_1407c0850` tests
/// `& 0x1ffff`).
pub(crate) const HIDE_BITS: i64 = 0x1ffff;
/// The bit a helmet sets in the face's element of 0x84 field 2 (FACT, `FUN_1407c3fb0`; OBSERVED).
pub const HELMET_HIDES_FACE: i64 = 8;
/// The bit the authority sets in the weapon's element of 0x84 field 2 while its player fishes,
/// which takes the weapon's parts off (FACT `FUN_1406d36c0`, `FUN_1407c1db0 (eq, 0, 1, 4)`;
/// OBSERVED `{2: [0: 4]}` on an observer).
pub const POLE_HIDES_WEAPON: i64 = 4;
/// The attach point of a fishing pole in its player's hand (FACT `FUN_1406d36c0`).
pub const POLE_POINT: &str = "AP_pole";
/// The head's field 0 bit of a shown face (FACT, `FUN_1407c3d70`).
const FACE_BIT: i64 = 4;
/// A blueprint whose name starts so shows its part but sets no head bit (FACT, `FUN_1407c3d70`).
const HIDE_PREFIX: &str = "hide_";
/// The hair under which a hat that is not a helmet sits as on a bald head: its part's field 4
/// (FACT 103-475 `0x1407f45d0`).
pub const BALD_HAIR: &str = "C_P_hair_bald";
/// The hat part's field 4 on [`BALD_HAIR`] (FACT, as [`BALD_HAIR`]).
const BALD_HAT_MODE: i64 = 4;

/// The appearance type an appearance of an item type takes when it names none (FACT,
/// `FUN_1407d4990`).
#[must_use]
pub fn default_appearance_type(item: i64) -> i64 {
    match item {
        item_type::WEAPON_PISTOL => appearance_type::WEAPON_PISTOL,
        item_type::WEAPON_BOW => appearance_type::WEAPON_BOW,
        item_type::WEAPON_STAFF => appearance_type::WEAPON_STAFF,
        item_type::WEAPON_SPEAR => appearance_type::WEAPON_SPEAR,
        item_type::WEAPON_FIST => appearance_type::WEAPON_FIST,
        item_type::HAT => appearance_type::HAT,
        item_type::FACE => appearance_type::FACE,
        item_type::WEAPON_MELEE => appearance_type::WEAPON_MELEE,
        item_type::RING_MAX_HEALTH => appearance_type::RING_MAX_HEALTH,
        item_type::RING_LASERMANCY => appearance_type::RING_LASERMANCY,
        item_type::RING_PHYSICAL_DAMAGE => appearance_type::RING_PHYSICAL_DAMAGE,
        item_type::RING_MAGIC_DAMAGE => appearance_type::RING_MAGIC_DAMAGE,
        item_type::PVP_BANNER => appearance_type::PVP_BANNER,
        _ => appearance_type::NONE,
    }
}

/// What the look of an item comes from: its model, the keys of its name and description, its
/// item type and its effects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemLook {
    /// 0x4A field 0: the blueprint.
    pub blueprint: String,
    /// 0x62 field 1: the name key.
    pub name_key: String,
    /// 0x62 field 5: the description key.
    pub description_key: String,
    /// 0x62 field 10: the item type.
    pub item_type: i64,
    /// 0x100 field 9: the effects the part at the class's effects point carries.
    pub effects: String,
}

/// A style: an appearance of the loot pools, the item type its pool is of and its group there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style {
    /// The appearance, its type filled in from the item type where it named none.
    pub appearance: Appearance,
    /// The item type of its pool.
    pub item_type: i64,
    /// The name of its group in the pool (`NeonNinjaCostume`, `Event`, ...).
    pub group: String,
}

impl Style {
    /// The style's name: its blueprint, or a banner's prefab (FACT, `FUN_1407d5510`).
    #[must_use]
    pub fn name(&self) -> &str {
        if self.appearance.appearance_type == appearance_type::PVP_BANNER
            && self.appearance.blueprint.is_empty()
        {
            &self.appearance.prefab
        } else {
            &self.appearance.blueprint
        }
    }
}

/// The look of gear: each class's attach points, the items that show on a model and the styles
/// there are (module docs).
#[derive(Debug, Clone, Default)]
pub struct GearLooks {
    /// Per class wire number: the class file's field 9.
    entries: BTreeMap<i64, Vec<AttachPoint>>,
    /// Per item prefab (the short path): its look.
    items: BTreeMap<String, ItemLook>,
    /// The styles, in pool order.
    styles: Vec<Style>,
    /// Each style's index in `styles`, by its name in ASCII lower case.
    by_name: BTreeMap<String, usize>,
    /// Each style's name in ASCII lower case by its short name ([`short_name`]); `None` for a
    /// short name two styles of other names share.
    by_short: BTreeMap<String, Option<String>>,
    /// The classes' own heads, by wire number (module docs).
    heads: CustomHeads,
}

/// A style's short name, as an admin may type it (ours): its name in ASCII lower case without
/// the folder, the `[author]` tag and `.blueprint` (`equipment_helm_neon_ninja_lunar` for
/// `equipment_helm_neon_ninja_lunar[Thelgmo].blueprint`).
pub(super) fn short_name(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".blueprint").unwrap_or(&name);
    let name = name.rsplit('/').next().unwrap_or(name);
    match (name.find('['), name.rfind(']')) {
        (Some(open), Some(close)) if open < close => {
            format!("{}{}", &name[..open], &name[close + 1..])
        }
        _ => name.to_owned(),
    }
}

impl GearLooks {
    /// The look of gear from these parts: each class's field 9 by wire number, the items' looks by
    /// prefab and the styles, for tests and [`GearLooks::load`].
    #[must_use]
    pub fn from_parts(
        entries: BTreeMap<i64, Vec<AttachPoint>>,
        items: BTreeMap<String, ItemLook>,
        styles: Vec<Style>,
    ) -> Self {
        let by_name = styles
            .iter()
            .enumerate()
            .map(|(index, style)| (style.name().to_ascii_lowercase(), index))
            .collect();
        let mut by_short: BTreeMap<String, Option<String>> = BTreeMap::new();
        for style in &styles {
            let name = style.name().to_ascii_lowercase();
            by_short
                .entry(short_name(&name))
                .and_modify(|found| {
                    if found.as_ref() != Some(&name) {
                        *found = None;
                    }
                })
                .or_insert(Some(name));
        }
        Self {
            entries,
            items,
            styles,
            by_name,
            by_short,
            heads: CustomHeads::new(),
        }
    }

    /// It with `heads` as the classes' own heads, by wire number (module docs).
    #[must_use]
    pub fn with_heads(self, heads: CustomHeads) -> Self {
        Self { heads, ..self }
    }

    /// The head of the class `class` (a wire number) with the barbershop's `kept` over its own:
    /// each field `kept` chose, else the class's own (module docs); `None` for neither.
    #[must_use]
    pub fn head_of(&self, class: i64, kept: Option<&CustomHead>) -> Option<CustomHead> {
        let own = self.heads.get(&class);
        let Some(kept) = kept else {
            return own.cloned();
        };
        let Some(own) = own else {
            return Some(kept.clone());
        };
        let text = |kept: &String, own: &String| match kept.is_empty() {
            true => own.clone(),
            false => kept.clone(),
        };
        Some(CustomHead {
            race: text(&kept.race, &own.race),
            head: text(&kept.head, &own.head),
            hair: text(&kept.hair, &own.hair),
            eyes: text(&kept.eyes, &own.eyes),
            hair_color: kept.hair_color.or(own.hair_color),
            eye_color: kept.eye_color.or(own.eye_color),
        })
    }

    /// Every class's head of `profile`'s player: [`GearLooks::head_of`] its barbershop's.
    fn heads_of(&self, profile: &PlayerProfile) -> CustomHeads {
        let classes = self.heads.keys().chain(profile.heads.keys());
        let heads = classes.filter_map(|class| {
            let head = self.head_of(*class, profile.heads.get(class))?;
            Some((*class, head))
        });
        heads.collect()
    }

    /// Reads it from the install: the classes of `classes`, the item catalog's gear and the loot
    /// pools' appearances.
    ///
    /// # Errors
    ///
    /// [`libretrv_content::Error`] when an archive entry cannot be read.
    pub fn load(
        install: &Install,
        classes: &[(i64, &str)],
    ) -> Result<Self, libretrv_content::Error> {
        let mut entries = BTreeMap::new();
        for (number, stem) in classes {
            let data = install.read(&format!("{}/{stem}.binfab", tables::CLASS_DIR))?;
            let gear = tables::class_gear(&data).unwrap_or_default();
            entries.insert(*number, gear.attach_points);
        }
        let catalog = ItemCatalog::load(install)?;
        let items = catalog
            .under("")
            .filter(|item| default_appearance_type(item.item_type) != appearance_type::NONE)
            .filter_map(|item| {
                let blueprint = item.blueprint.clone()?;
                Some((
                    item.path.clone(),
                    ItemLook {
                        blueprint,
                        name_key: item.name_key.clone(),
                        description_key: item.description_key.clone(),
                        item_type: item.item_type,
                        effects: item
                            .gear
                            .as_ref()
                            .map(|gear| gear.effects.clone())
                            .unwrap_or_default(),
                    },
                ))
            })
            .collect();
        let pools = tables::AppearancePools::load(install)?;
        let styles = pools
            .pools
            .iter()
            .filter_map(|pool| {
                let item = item_type::ALL
                    .iter()
                    .find(|(_, name)| name.eq_ignore_ascii_case(&pool.name))
                    .map(|(value, _)| *value)?;
                let groups = pool.groups.iter();
                let appearances = groups.flat_map(|group| {
                    let named = group.appearances.iter();
                    named.map(move |appearance| (&group.name, appearance))
                });
                Some(appearances.map(move |(group, appearance)| {
                    let mut appearance = appearance.clone();
                    if appearance.appearance_type == appearance_type::NONE {
                        appearance.appearance_type = default_appearance_type(item);
                    }
                    Style {
                        appearance,
                        item_type: item,
                        group: group.clone(),
                    }
                }))
            })
            .flatten()
            .collect();
        let catalogue = install.read(tables::HEADS_PATH)?;
        let numbers: Vec<i64> = classes.iter().map(|(number, _)| *number).collect();
        let heads = tables::class_heads(&catalogue)
            .into_iter()
            .filter(|(class, _)| numbers.contains(class))
            .map(|(class, own)| {
                let head = CustomHead {
                    race: own.race,
                    head: own.head,
                    hair: own.hair,
                    eyes: own.eyes,
                    ..CustomHead::default()
                };
                (class, head)
            });
        Ok(Self::from_parts(entries, items, styles).with_heads(heads.collect()))
    }

    /// It with `style` after its styles, for tests.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_style(self, style: Style) -> Self {
        let styles = self.styles.into_iter().chain([style]).collect();
        Self::from_parts(self.entries, self.items, styles).with_heads(self.heads)
    }

    /// The style named `name` (ASCII case ignored).
    #[must_use]
    pub fn style(&self, name: &str) -> Option<&Style> {
        self.by_name
            .get(&name.to_ascii_lowercase())
            .and_then(|index| self.styles.get(*index))
    }

    /// The style an admin or a data file names: by its name (ASCII case ignored), else by its
    /// short name, without the folder, the `[author]` tag and `.blueprint`, when no other style
    /// shares it (ours); the client's own requests name a style whole ([`GearLooks::style`]).
    #[must_use]
    pub fn style_named(&self, name: &str) -> Option<&Style> {
        self.style(name).or_else(|| {
            let whole = self.by_short.get(&short_name(name))?.as_deref()?;
            self.style(whole)
        })
    }

    /// Every style, in pool order: those a player may own (0x1BC field 0 lists those it owns,
    /// `super::PlayerBuilder::owns`).
    pub fn styles(&self) -> impl Iterator<Item = &Style> {
        self.styles.iter()
    }

    /// Whether a piece of `item_type` hangs on the model of the class of wire number `class`: its
    /// file names an attach point for the type, as every class's does for the hat and the face
    /// (FACT, the install; the authority's check of the type, `FUN_1406cd950`, INFERRED the same).
    #[must_use]
    pub fn fits(&self, class: i64, item_type: i64) -> bool {
        self.entries
            .get(&class)
            .is_some_and(|entries| entries.iter().any(|entry| entry.item_type == item_type))
    }

    /// The first entry of the class of wire number `class` for a weapon, the one an armed
    /// summon copies (item types 4, 5, 6, 8, 9 and 14: the mask 0x4370 of FACT `FUN_1407ef640`,
    /// `FUN_14079f270`).
    #[must_use]
    pub fn weapon_entry(&self, class: i64) -> Option<&AttachPoint> {
        let weapons = [
            item_type::WEAPON_PISTOL,
            item_type::WEAPON_BOW,
            item_type::WEAPON_STAFF,
            item_type::WEAPON_SPEAR,
            item_type::WEAPON_FIST,
            item_type::WEAPON_MELEE,
        ];
        let entries = self.entries.get(&class)?;
        entries
            .iter()
            .find(|entry| weapons.contains(&entry.item_type))
    }

    /// The look of the item prefab `path`, when it has a model.
    #[must_use]
    pub fn item(&self, path: &str) -> Option<&ItemLook> {
        self.items.get(path)
    }

    /// The attach points of the class of wire number `class` in the rig, in key order: each part
    /// and effects point its file names, first seen first, a hat's at `AP_hat` and a face's at
    /// `AP_face` (module docs).
    #[must_use]
    pub fn points(&self, class: i64) -> Vec<String> {
        let mut points: Vec<String> = Vec::new();
        for entry in self.entries.get(&class).into_iter().flatten() {
            for point in [part_point(entry), entry.effects.as_str()] {
                if !point.is_empty() && !points.iter().any(|p| p == point) {
                    points.push(point.to_owned());
                }
            }
        }
        points
    }

    /// The look an item shows in `class` (a wire number) with `profile`'s styles: the style of
    /// its item type there when it has one that fits, else its own; `None` for an item without a
    /// model.
    #[must_use]
    pub fn worn(&self, profile: &PlayerProfile, class: i64, item: &Item) -> Option<Worn> {
        let own = self.items.get(&item.prefab)?;
        let gear = match &item.data {
            ItemData::Gear(gear) => Some(gear),
            _ => None,
        };
        let rolled = gear.and_then(|gear| gear.look.as_ref());
        let style = profile
            .styles
            .get(&class)
            .and_then(|styles| styles.get(&own.item_type))
            .and_then(|name| self.style(name))
            .filter(|style| style.item_type == own.item_type);
        let (blueprint, name_key, description_key) = match (style, rolled) {
            (Some(style), _) => (
                style.name().to_owned(),
                style.appearance.name_key.clone(),
                style.appearance.description_key.clone(),
            ),
            (None, Some(look)) => (
                look.blueprint.clone(),
                look.name_key.clone(),
                look.description_key.clone(),
            ),
            (None, None) => (
                own.blueprint.clone(),
                own.name_key.clone(),
                own.description_key.clone(),
            ),
        };
        // The appearance the client holds for it: the style's, else the pools' entry of its
        // blueprint (FACT, `FUN_1406cce30` looks the item's blueprint up there).
        let appearance_type = style
            .map(|style| style.appearance.appearance_type)
            .or_else(|| {
                self.style(&blueprint)
                    .map(|style| style.appearance.appearance_type)
            })
            .unwrap_or(appearance_type::NONE);
        Some(Worn {
            blueprint,
            name_key,
            description_key,
            item_type: own.item_type,
            effects: gear
                .and_then(|gear| gear.effects.clone())
                .unwrap_or_else(|| own.effects.clone()),
            appearance_type,
            styled: style.is_some(),
        })
    }

    /// The gear's parts of `profile`'s player in its active class, by key, with the head and the
    /// face's hide (module docs); `head_scale` is the head's, 0x178 field 2.
    fn gear(&self, profile: &PlayerProfile, head_scale: f32) -> (BTreeMap<u64, Part>, Head, bool) {
        let class = profile.active_class;
        let points = self.points(class);
        let worn = |slot: i64| {
            let at = class_slot(usize::try_from(class).ok()?, slot)?;
            if profile.unbound.contains(&slot) {
                return None;
            }
            let item = &profile
                .inventory
                .container(ContainerKind::Class)?
                .get(at)?
                .item;
            self.worn(profile, class, item)
        };
        let (hat, face, weapon) = (
            worn(slot_type::HAT),
            worn(slot_type::FACE),
            worn(slot_type::WEAPON),
        );
        let helmet = hat
            .as_ref()
            .is_some_and(|hat| hat.appearance_type == appearance_type::HELMET);
        let face_hidden = helmet;
        let weapon = weapon.filter(|_| profile.weapon_hidden & HIDE_BITS == 0);
        let face = face.filter(|_| !face_hidden);
        let heads = self.heads_of(profile);
        let bald = heads.get(&class).is_some_and(|head| head.hair == BALD_HAIR);
        let mut parts: BTreeMap<String, Part> = BTreeMap::new();
        let entries = self
            .entries
            .get(&class)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for (slot, worn) in [
            (slot_type::WEAPON, &weapon),
            (slot_type::HAT, &hat),
            (slot_type::FACE, &face),
        ] {
            let Some(worn) = worn else { continue };
            for entry in entries.iter().filter(|e| e.item_type == worn.item_type) {
                let point = match slot {
                    slot_type::HAT => "AP_hat",
                    slot_type::FACE => "AP_face",
                    _ => entry.part.as_str(),
                };
                let part = parts
                    .entry(point.to_owned())
                    .or_insert_with(|| Part::at(point));
                part.blueprint.clone_from(&worn.blueprint);
                if slot == slot_type::WEAPON {
                    part.mode = entry.part_mode;
                } else {
                    part.scale = head_scale;
                }
                if slot == slot_type::HAT && bald && !helmet {
                    part.mode = BALD_HAT_MODE;
                }
                if !entry.effects.is_empty() {
                    let effects = parts
                        .entry(entry.effects.clone())
                        .or_insert_with(|| Part::at(&entry.effects));
                    effects.effects.clone_from(&worn.effects);
                }
            }
        }
        let keyed = parts
            .into_iter()
            .filter_map(|(point, part)| {
                let key = points.iter().position(|p| *p == point)?;
                Some((key as u64, part))
            })
            .collect();
        let shown = |worn: &Option<Worn>| {
            worn.as_ref()
                .map(|worn| worn.blueprint.clone())
                .unwrap_or_default()
        };
        let mut mode = 0;
        if let Some(hat) = &hat
            && !hat.blueprint.starts_with(HIDE_PREFIX)
        {
            mode |= match hat.appearance_type {
                appearance_type::HAT => 1,
                appearance_type::HELMET => 2,
                _ => 0,
            };
        }
        if let Some(face) = &face
            && !face.blueprint.starts_with(HIDE_PREFIX)
        {
            mode |= FACE_BIT;
        }
        let head = Head {
            mode,
            hat: shown(&hat),
            face: shown(&face),
            class: profile.active_class,
            custom: match heads.is_empty() {
                true => Default::default(),
                false => (heads, profile.active_class),
            },
            hidden: false,
        };
        (keyed, head, face_hidden)
    }

    /// The look of `profile`'s player: the gear's parts at the class's points' keys and `skin`'s
    /// parts after them, on `skeleton`, with the head and the face's hide (module docs).
    #[must_use]
    pub fn look(
        &self,
        profile: &PlayerProfile,
        skeleton: &str,
        skin: &[Part],
        head_scale: f32,
    ) -> Look {
        let (mut parts, head, face_hidden) = self.gear(profile, head_scale);
        let after = self.points(profile.active_class).len() as u64;
        for (index, part) in skin.iter().enumerate() {
            parts.insert(after + index as u64, part.clone());
        }
        Look {
            skeleton: skeleton.to_owned(),
            parts,
            head,
            face_hidden,
        }
    }

    /// What every class's styled items show in place of their own look, by the class inventory's
    /// local slot: for each item whose class has a style of its item type ([`GearLooks::worn`]).
    #[must_use]
    pub fn restyled(&self, profile: &PlayerProfile) -> BTreeMap<usize, Restyle> {
        let Some(container) = profile.inventory.container(ContainerKind::Class) else {
            return BTreeMap::new();
        };
        (0..container.len())
            .filter_map(|at| {
                let item = &container.get(at)?.item;
                let class = i64::try_from(at / CLASS_SLOTS).ok()?;
                let worn = self.worn(profile, class, item)?;
                worn.styled.then(|| (at, worn.restyle()))
            })
            .collect()
    }

    /// The class inventory slot's look its item has when it is not styled, for a style taken off:
    /// its own name, description and blueprint.
    #[must_use]
    pub fn own_restyle(&self, profile: &PlayerProfile, at: usize) -> Option<Restyle> {
        let item = &profile
            .inventory
            .container(ContainerKind::Class)?
            .get(at)?
            .item;
        let mut plain = profile.clone();
        plain.styles.clear();
        Some(self.worn(&plain, 0, item)?.restyle())
    }
}

/// The attach point of an entry's part: `AP_hat` for a hat, `AP_face` for a face, else the
/// entry's own (FACT, `FUN_1407c0850`).
fn part_point(entry: &AttachPoint) -> &str {
    match entry.item_type {
        item_type::HAT => "AP_hat",
        item_type::FACE => "AP_face",
        _ => entry.part.as_str(),
    }
}

/// The look an item shows ([`GearLooks::worn`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worn {
    /// The blueprint it shows.
    pub blueprint: String,
    /// The name key it shows.
    pub name_key: String,
    /// The description key it shows.
    pub description_key: String,
    /// Its item type.
    pub item_type: i64,
    /// Its effects (0x100 field 9).
    pub effects: String,
    /// The appearance type of the look it shows, −1 for none.
    pub appearance_type: i64,
    /// Whether a style gives it.
    pub styled: bool,
}

impl Worn {
    /// The item's components that show it: its name and description keys and its blueprint.
    #[must_use]
    pub fn restyle(&self) -> Restyle {
        Restyle {
            blueprint: self.blueprint.clone(),
            name_key: self.name_key.clone(),
            description_key: self.description_key.clone(),
        }
    }
}

/// One part of the rig, a `PartAttachment` (0x50 field 1's value).
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// Field 0: the blueprint, empty for an effects point.
    pub blueprint: String,
    /// Field 1: the attach point.
    pub point: String,
    /// Field 2: the effects.
    pub effects: String,
    /// Field 3: the scale (the client's default 1).
    pub scale: f32,
    /// Field 4: an enum (the client's default 0).
    pub mode: i64,
    /// Field 5: a bool (the client's default true).
    pub flag: bool,
    /// Field 6: a skin part's `ParticleRenderPriorities`, as its file writes it.
    pub priorities: Vec<(u64, i64)>,
}

impl Part {
    /// A part at `point` with the client's defaults, as the authority adds one (FACT,
    /// `FUN_14077db70`).
    #[must_use]
    pub fn at(point: &str) -> Self {
        Self {
            blueprint: String::new(),
            point: point.to_owned(),
            effects: String::new(),
            scale: 1.0,
            mode: 0,
            flag: true,
            priorities: Vec::new(),
        }
    }

    /// The part whole, as an entity carries it: every field.
    pub(super) fn whole(&self) -> Val {
        let mut obj = Obj::new()
            .with(0, Val::Str(self.blueprint.clone()))
            .with(1, Val::Str(self.point.clone()))
            .with(2, Val::Str(self.effects.clone()))
            .with(3, Val::F32(self.scale))
            .with(4, Val::Int(self.mode))
            .with(5, Val::Bool(self.flag));
        if !self.priorities.is_empty() {
            let mut priorities = Obj::new();
            for (num, value) in &self.priorities {
                priorities.put(0, *num, Val::Int(*value));
            }
            obj.put(0, 6, Val::Obj(priorities));
        }
        Val::Obj(obj)
    }

    /// The part as an inserted entry carries it: the fields that are not the client's defaults,
    /// the attach point always (OBSERVED: fields 0 and 1, 3 for a hat or face, 4 for a weapon's
    /// mode, 2 for effects, 1 alone for an effects point without any).
    pub(super) fn inserted(&self) -> Val {
        let mut obj = Obj::new();
        if !self.blueprint.is_empty() {
            obj.put(0, 0, Val::Str(self.blueprint.clone()));
        }
        obj.put(0, 1, Val::Str(self.point.clone()));
        if !self.effects.is_empty() {
            obj.put(0, 2, Val::Str(self.effects.clone()));
        }
        if self.scale != 1.0 {
            obj.put(0, 3, Val::F32(self.scale));
        }
        if self.mode != 0 {
            obj.put(0, 4, Val::Int(self.mode));
        }
        if !self.flag {
            obj.put(0, 5, Val::Bool(false));
        }
        if !self.priorities.is_empty() {
            let mut priorities = Obj::new();
            for (num, value) in &self.priorities {
                priorities.put(0, *num, Val::Int(*value));
            }
            obj.put(0, 6, Val::Obj(priorities));
        }
        Val::Obj(obj)
    }
}

/// The head's fields the gear and the barbershop set, 0xDC (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    /// Field 0: the hat's (1, 2) and the face's (4) bits.
    pub mode: i64,
    /// Field 8: the hat's blueprint, empty for none.
    pub hat: String,
    /// Field 9: the face's blueprint, empty for none.
    pub face: String,
    /// Field 7: the active class's wire number, 0x14 f2's (OBSERVED in 190 of 190 arrivals, aw
    /// and na, 103-473).
    pub class: i64,
    /// Fields 5 and 6: the barbershop's head of each class, by wire number, and the active
    /// class's number; empty for a player whose classes have none.
    pub custom: (CustomHeads, i64),
    /// Field 4: no head drawn, while a polymorph that hides the hat and the face holds (module
    /// docs).
    pub hidden: bool,
}

/// The heads of a player's classes, by class wire number: the barbershop's as the store keeps
/// them, or the classes' own and those over them ([`GearLooks::head_of`]).
pub type CustomHeads = BTreeMap<i64, CustomHead>;

/// The client's `HeadState` head, hair and eye models and race (FACT, its constructor
/// `0x140696a00`; OBSERVED in the official profile: 17 elements of f5 and f6).
const DEFAULT_HEAD: (&str, &str, &str, &str) =
    ("C_P_head_male_01", "C_P_hair_male_02", "C_P_eyes", "Lady");
/// Its eyes' (f3) and hair's (f4) colours as [`Val::Color`] writes them: the wire's `ff ff 3f 3f`
/// and `ff e5 8c 33` (FACT and OBSERVED as [`DEFAULT_HEAD`]).
const DEFAULT_COLORS: (u32, u32) = (0x3f3f_ffff, 0x338c_e5ff);

/// A class's head, 0xDC's `CustomHeadComponent.HeadState` (module docs): its own, or what a
/// preview's `SetRace`, `SetHeadModel`, `SetHairModel`, `SetEyeModel`, `SetHairColor` and
/// `SetEyeColor` chose. An empty field is the client's default ([`CustomHead::state`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CustomHead {
    /// f7: the race, a `$CustomHead_Race_*` key (OBSERVED `$CustomHead_Race_Guy`).
    pub race: String,
    /// f0: the head's model.
    pub head: String,
    /// f1: the hair's model.
    pub hair: String,
    /// f2: the eyes' model.
    pub eyes: String,
    /// f4: the hair's colour, the event's four bytes read big-endian (OBSERVED: `d2 1e 00 ff`
    /// became `0xD21E00FF`).
    pub hair_color: Option<u32>,
    /// f3: the eyes' colour, read as the hair's.
    pub eye_color: Option<u32>,
}

impl CustomHead {
    /// Whether it chose nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Its `HeadState` whole: each field it chose, the client's default for the others, f8 left
    /// out (module docs).
    #[must_use]
    pub fn state(&self) -> Obj {
        let text = |text: &String, default: &str| match text.is_empty() {
            true => Val::Str(default.to_owned()),
            false => Val::Str(text.clone()),
        };
        Obj::new()
            .with(0, text(&self.head, DEFAULT_HEAD.0))
            .with(1, text(&self.hair, DEFAULT_HEAD.1))
            .with(2, text(&self.eyes, DEFAULT_HEAD.2))
            .with(3, Val::Color(self.eye_color.unwrap_or(DEFAULT_COLORS.0)))
            .with(4, Val::Color(self.hair_color.unwrap_or(DEFAULT_COLORS.1)))
            .with(7, text(&self.race, DEFAULT_HEAD.3))
    }
}

/// The head update that answers an `ApplyPreview` of `head` on the class `class` (a wire number),
/// to the player and to the others who see it: f3 false, f5's element of the class and f6 the
/// head, f6 with f8 false, and f10 −1 (OBSERVED, na 08:52.449, in that one update).
///
/// # Errors
///
/// [`BuildError`] when the delta does not fit the client's class, a bug here.
pub fn applied_head(class: i64, head: &CustomHead) -> Result<Vec<u8>, BuildError> {
    let mut delta = Delta::new(HEAD)?;
    delta.set(3, Val::Bool(false))?;
    let index = u64::try_from(class).unwrap_or_default();
    delta.set_index(5, CLASS_COUNT as u64, index, Val::Obj(head.state()))?;
    let mut current = head.state();
    current.put(0, 8, Val::Bool(false));
    delta.set(6, Val::Obj(current))?;
    delta.set(10, Val::Int(-1))?;
    Ok(delta.encode())
}

/// A player's look: its rig, the head's fields and the face's hide (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Look {
    /// 0x50 field 0: the skeleton.
    pub skeleton: String,
    /// 0x50 field 1: the parts, by key.
    pub parts: BTreeMap<u64, Part>,
    /// The head's fields.
    pub head: Head,
    /// Whether a helmet hides the face.
    pub face_hidden: bool,
}

impl Look {
    /// The rig, whole.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the body does not fit the client's class, a bug here.
    pub fn rig(&self) -> Result<Body, BuildError> {
        let mut rig = Body::new(RIG)?;
        rig.set(0, Val::Str(self.skeleton.clone()))?;
        rig.set(
            1,
            Val::Map(
                self.parts
                    .iter()
                    .map(|(key, part)| (*key, part.whole()))
                    .collect(),
            ),
        )?;
        Ok(rig)
    }

    /// The head, whole: the gear's fields, the rest at the client's defaults.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the body does not fit the client's class, a bug here.
    pub fn head(&self) -> Result<Body, BuildError> {
        let mut head = Body::new(HEAD)?;
        if self.head.mode != 0 {
            head.set(0, Val::Int(self.head.mode))?;
        }
        if !self.head.hat.is_empty() {
            head.set(8, Val::Str(self.head.hat.clone()))?;
        }
        if !self.head.face.is_empty() {
            head.set(9, Val::Str(self.head.face.clone()))?;
        }
        head.set(7, Val::Int(self.head.class))?;
        if self.head.hidden {
            head.set(4, Val::Bool(true))?;
        }
        let (heads, class) = &self.head.custom;
        if !heads.is_empty() {
            let state = |at: i64| heads.get(&at).map_or_else(Obj::new, CustomHead::state);
            let all = (0..CLASS_COUNT as i64).map(|at| Val::Obj(state(at)));
            head.set(5, Val::List(all.collect()))?;
            if let Some(current) = heads.get(class) {
                head.set(6, Val::Obj(current.state()))?;
            }
        }
        Ok(head)
    }

    /// The face's element of 0x84 field 2: [`HELMET_HIDES_FACE`] under a helmet, else 0.
    #[must_use]
    pub fn face_hide(&self) -> i64 {
        if self.face_hidden {
            HELMET_HIDES_FACE
        } else {
            0
        }
    }

    /// What changes from `before` to this look (module docs): the rig's entries that changed, or
    /// the rig whole for another skeleton, the face's hide element and the head's changed fields.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when a delta does not fit the client's class, a bug here.
    pub fn delta(&self, before: &Look) -> Result<LookDelta, BuildError> {
        let rig = if self.skeleton != before.skeleton {
            Some(self.rig()?.encode())
        } else if self.parts == before.parts {
            None
        } else {
            let mut rig = Delta::new(RIG)?;
            for key in before.parts.keys() {
                if !self.parts.contains_key(key) {
                    rig.remove_entry(1, *key)?;
                }
            }
            for (key, part) in &self.parts {
                if before.parts.get(key) != Some(part) {
                    rig.insert_entry(1, *key, part.inserted())?;
                }
            }
            rig.map_count(1, self.parts.len() as u64)?;
            Some(rig.encode())
        };
        let head = if self.head == before.head {
            None
        } else {
            let mut head = Delta::new(HEAD)?;
            // The mode goes with any change of the hat or the face, the same or not (OBSERVED na,
            // 6 of 6 hat and face equips).
            let worn = |head: &Head| (head.mode, head.hat.clone(), head.face.clone());
            if worn(&self.head) != worn(&before.head) {
                head.set(0, Val::Int(self.head.mode))?;
            }
            if self.head.hat != before.head.hat {
                head.set(8, Val::Str(self.head.hat.clone()))?;
            }
            if self.head.face != before.head.face {
                head.set(9, Val::Str(self.head.face.clone()))?;
            }
            if self.head.class != before.head.class {
                head.set(7, Val::Int(self.head.class))?;
            }
            if self.head.hidden != before.head.hidden {
                head.set(4, Val::Bool(self.head.hidden))?;
            }
            // A class's head changed, or another class's shows (a switch): its element and f6,
            // whole, the client's default head for a class without one (module docs).
            let ((heads, class), (was, was_class)) = (&self.head.custom, &before.head.custom);
            for (at, custom) in heads
                .iter()
                .filter(|(at, custom)| was.get(*at) != Some(*custom))
            {
                let index = u64::try_from(*at).unwrap_or_default();
                head.set_index(5, CLASS_COUNT as u64, index, Val::Obj(custom.state()))?;
            }
            let current = heads.get(class);
            if current != was.get(was_class) {
                head.set(6, Val::Obj(current.cloned().unwrap_or_default().state()))?;
            }
            Some(head.encode())
        };
        Ok(LookDelta {
            rig,
            face_hide: (self.face_hidden != before.face_hidden).then(|| self.face_hide()),
            head,
        })
    }
}

/// The styles component, 0x1B6, of `profile`: for each of the 18 classes its element, field 0
/// the style name at each item type ([`STYLE_SLOTS`]), empty for none, field 1 its pet
/// appearance and field 2 its geode companion appearance, "" for none
/// ([`PlayerProfile::ally_looks`]; FACT, the handlers `FUN_1406cdcf0` and `FUN_1406ce720` write
/// the active class's element at +0xe8 and +0x130).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub(crate) fn styles_body(profile: &PlayerProfile) -> Result<Body, BuildError> {
    let mut body = Body::new(STYLES)?;
    body.set(
        0,
        Val::List(
            (0..CLASS_COUNT)
                .map(|class| class_styles(profile, class))
                .collect(),
        ),
    )?;
    Ok(body)
}

/// The element of 0x1B6 field 0 of the class `class`: `{f0: its names by item type, f1: its pet
/// appearance, f2: its geode companion appearance}`, the appearances when set.
fn class_styles(profile: &PlayerProfile, class: usize) -> Val {
    let mut element = Obj::new().with(0, Val::List(style_names(profile, class)));
    let (pet, companion) = ally_look(profile, class);
    for (field, key) in [(1, pet), (2, companion)] {
        if !key.is_empty() {
            element = element.with(field, Val::Str(key));
        }
    }
    Val::Obj(element)
}

/// The pet and geode companion appearances of `profile`'s class `class`, "" for none.
fn ally_look(profile: &PlayerProfile, class: usize) -> (String, String) {
    let look = i64::try_from(class)
        .ok()
        .and_then(|class| profile.ally_looks.get(&class));
    look.map(|look| (look.pet.clone(), look.companion.clone()))
        .unwrap_or_default()
}

/// The style names of `profile`'s class `class` by item type ([`STYLE_SLOTS`]), empty for none.
fn style_names(profile: &PlayerProfile, class: usize) -> Vec<Val> {
    let styles = i64::try_from(class)
        .ok()
        .and_then(|class| profile.styles.get(&class));
    (0..STYLE_SLOTS)
        .map(|item| {
            let name = i64::try_from(item)
                .ok()
                .and_then(|item| styles.and_then(|styles| styles.get(&item)))
                .cloned()
                .unwrap_or_default();
            Val::Str(name)
        })
        .collect()
}

/// The delta of 0x1B6 from `before`'s styles to `after`'s: each class whose styles changed, its
/// element with the names that changed alone (OBSERVED na 11:21: one class's element, one name in
/// it), and the ally appearances that changed (ours, the same form); `None` when no class's
/// changed.
///
/// # Errors
///
/// [`BuildError`] when the delta does not fit the client's class, a bug here.
pub(crate) fn styles_change(
    before: &PlayerProfile,
    after: &PlayerProfile,
) -> Result<Option<Vec<u8>>, BuildError> {
    let mut delta = Delta::new(STYLES)?;
    let mut any = false;
    for class in 0..CLASS_COUNT {
        let was = style_names(before, class);
        let items: Vec<(u64, Val)> = (style_names(after, class).into_iter().enumerate())
            .filter(|(item, name)| was[*item] != *name)
            .map(|(item, name)| (item as u64, name))
            .collect();
        let (mut element, changed) = (Obj::new(), !items.is_empty());
        if changed {
            let count = STYLE_SLOTS as u64;
            element = element.with(0, Val::Elements { count, items });
        }
        let (was, now) = (ally_look(before, class), ally_look(after, class));
        let looks = [(1, was.0, now.0), (2, was.1, now.1)];
        let looks = looks.into_iter().filter(|(_, was, now)| was != now);
        let looks: Vec<(u64, String)> = looks.map(|(field, _, now)| (field, now)).collect();
        for (field, key) in &looks {
            element = element.with(*field, Val::Str(key.clone()));
        }
        if changed || !looks.is_empty() {
            delta.set_index(0, CLASS_COUNT as u64, class as u64, Val::Obj(element))?;
            any = true;
        }
    }
    Ok(any.then(|| delta.encode()))
}

#[cfg(test)]
mod tests {
    use libretrv_content::binfab::Value;
    use libretrv_entity::{Change, ComponentView};
    use libretrv_world::EntityId;
    use libretrv_world::inventory::Slot;

    use super::*;

    /// A gunslinger-like class 1: two pistol parts with their effects apart, a hat and a face.
    fn looks() -> GearLooks {
        let entry = |part: &str, effects: &str, item_type, part_mode| AttachPoint {
            part: part.into(),
            effects: effects.into(),
            item_type,
            part_mode,
        };
        let entries = [(
            1,
            vec![
                entry("prop_r_JNT", "VFX_weapon_r", item_type::WEAPON_PISTOL, 0),
                entry("prop_l_JNT", "VFX_weapon_l", item_type::WEAPON_PISTOL, 3),
                entry("AP_hat", "AP_hat", item_type::HAT, 0),
                entry("AP_face", "AP_face", item_type::FACE, 0),
            ],
        )]
        .into();
        let item = |blueprint: &str, item_type, effects: &str| ItemLook {
            blueprint: blueprint.into(),
            name_key: format!("${blueprint}_name"),
            description_key: format!("${blueprint}_desc"),
            item_type,
            effects: effects.into(),
        };
        let items = [
            (
                "equipment/zq_pistols".to_owned(),
                item(
                    "zq_pistols.blueprint",
                    item_type::WEAPON_PISTOL,
                    "zq_sparks.pkfx",
                ),
            ),
            (
                "equipment/zq_hat".to_owned(),
                item("zq_hat.blueprint", item_type::HAT, ""),
            ),
            (
                "equipment/zq_helm".to_owned(),
                item("zq_helm.blueprint", item_type::HAT, ""),
            ),
            (
                "equipment/zq_face".to_owned(),
                item("zq_face.blueprint", item_type::FACE, ""),
            ),
        ]
        .into();
        let style = |blueprint: &str, kind, item_type| Style {
            appearance: Appearance {
                blueprint: blueprint.into(),
                name_key: format!("${blueprint}_name"),
                description_key: format!("${blueprint}_desc"),
                appearance_type: kind,
                tags: Vec::new(),
                prefab: String::new(),
            },
            item_type,
            group: String::new(),
        };
        let styles = vec![
            style("zq_hat.blueprint", appearance_type::HAT, item_type::HAT),
            style("zq_helm.blueprint", appearance_type::HELMET, item_type::HAT),
            style("ZQ_Crown.blueprint", appearance_type::HAT, item_type::HAT),
            style("zq_face.blueprint", appearance_type::FACE, item_type::FACE),
        ];
        GearLooks::from_parts(entries, items, styles)
    }

    fn wearing(pieces: &[(i64, &str, u64)]) -> PlayerProfile {
        let mut profile = PlayerProfile::new("Zq", 1, [0.0; 3]);
        let class = profile
            .inventory
            .container_mut(ContainerKind::Class)
            .unwrap();
        for (slot, prefab, id) in pieces {
            class.put(
                class_slot(1, *slot).unwrap(),
                Some(Slot {
                    item: Item {
                        id: EntityId(*id),
                        prefab: (*prefab).into(),
                        data: ItemData::Plain,
                        locked: None,
                        decay: Vec::new(),
                    },
                    count: 1,
                }),
            );
        }
        profile
    }

    fn skin() -> Vec<Part> {
        let mut torso = Part::at("AP_chest");
        torso.blueprint = "C_P_zq_torso".into();
        let mut hand = Part::at("AP_l_hand");
        hand.blueprint = "C_P_zq_hand".into();
        vec![torso, hand]
    }

    fn look(profile: &PlayerProfile) -> Look {
        looks().look(profile, "zq.skeleton.gr2", &skin(), 0.588)
    }

    #[test]
    fn the_gear_hangs_at_its_points_keys_before_the_skin() {
        let profile = wearing(&[
            (slot_type::WEAPON, "equipment/zq_pistols", 41),
            (slot_type::HAT, "equipment/zq_hat", 42),
            (slot_type::FACE, "equipment/zq_face", 43),
        ]);
        assert_eq!(
            looks().points(1),
            [
                "prop_r_JNT",
                "VFX_weapon_r",
                "prop_l_JNT",
                "VFX_weapon_l",
                "AP_hat",
                "AP_face"
            ]
        );
        let shown = look(&profile);
        let at = |key: u64| &shown.parts[&key];
        assert_eq!(
            (at(0).point.as_str(), at(0).blueprint.as_str(), at(0).mode),
            ("prop_r_JNT", "zq_pistols.blueprint", 0)
        );
        // The effects hang apart, without a blueprint.
        assert_eq!(
            (
                at(1).point.as_str(),
                at(1).blueprint.as_str(),
                at(1).effects.as_str()
            ),
            ("VFX_weapon_r", "", "zq_sparks.pkfx")
        );
        assert_eq!((at(2).point.as_str(), at(2).mode), ("prop_l_JNT", 3));
        assert_eq!(at(3).point, "VFX_weapon_l");
        // The hat and the face at the head's scale, the weapon at the client's 1.
        assert_eq!((at(4).point.as_str(), at(4).scale), ("AP_hat", 0.588));
        assert_eq!((at(5).point.as_str(), at(5).scale), ("AP_face", 0.588));
        assert_eq!(at(0).scale, 1.0);
        assert_eq!(at(6).blueprint, "C_P_zq_torso");
        assert_eq!(at(7).blueprint, "C_P_zq_hand");
        assert_eq!(shown.parts.len(), 8);
        assert_eq!(
            shown.head,
            Head {
                mode: 1 | 4,
                hat: "zq_hat.blueprint".into(),
                face: "zq_face.blueprint".into(),
                class: 1,
                ..Head::default()
            }
        );
        assert!(!shown.face_hidden);
        // Without gear the skin keeps its keys, after the class's points.
        let bare = look(&PlayerProfile::new("Zq", 1, [0.0; 3]));
        assert_eq!(bare.parts.keys().copied().collect::<Vec<_>>(), [6, 7]);
        assert_eq!(
            bare.head,
            Head {
                class: 1,
                ..Head::default()
            }
        );
    }

    /// The bug: trvd never sent a class's own head, so the Revenant showed the client's default
    /// head and the Lunar Lancer no fox head. Class 1 here owns the Revenant's: its f5 element and
    /// f6 from the first look, every field written (the official element byte for byte where it
    /// keeps the defaults), the barbershop's hair over it, a hat on its bald hair at part mode 4
    /// and a helmet not; a switch to a class without one writes f6 back to the default head.
    #[test]
    fn a_class_shows_its_own_head_and_a_switch_away_puts_the_default_back() {
        let headless = CustomHead {
            race: "$CustomHead_Race_Headless".into(),
            head: "empty".into(),
            hair: BALD_HAIR.into(),
            eyes: "empty".into(),
            ..CustomHead::default()
        };
        let looks = looks().with_heads([(1, headless)].into());
        let look = |profile: &PlayerProfile| looks.look(profile, "zq.skeleton.gr2", &skin(), 0.588);
        let hat_mode = |profile: &PlayerProfile| {
            let parts = look(profile).parts.into_values();
            parts
                .filter(|part| part.point == "AP_hat")
                .map(|part| part.mode)
                .next()
        };
        let revenant = wearing(&[(slot_type::HAT, "equipment/zq_hat", 42)]);
        assert_eq!(hat_mode(&revenant), Some(BALD_HAT_MODE));
        assert_eq!(
            hat_mode(&wearing(&[(slot_type::HAT, "equipment/zq_helm", 44)])),
            Some(0)
        );

        let body = look(&revenant).head().unwrap().encode();
        let head = ComponentView::parse(HEAD, &body).unwrap();
        let model = |state: &Obj, num| state.get(0, num).cloned();
        let Some(Val::List(classes)) = head.get(0, 5) else {
            panic!("no f5 in {head:?}")
        };
        let (Val::Obj(own), Some(Val::Obj(current))) = (&classes[1], head.get(0, 6)) else {
            panic!("no head of class 1 in {head:?}");
        };
        for state in [own, &current] {
            assert_eq!(model(state, 0), Some(Val::Str("empty".into())));
            assert_eq!(model(state, 1), Some(Val::Str(BALD_HAIR.into())));
        }
        let Val::Obj(other) = &classes[0] else {
            panic!("{classes:?}")
        };
        assert_eq!(
            model(other, 0),
            None,
            "a class without one: the client's default"
        );

        // The barbershop's hair over the class's own head, the rest its own.
        let dressed = revenant.clone().with_heads(
            [(
                1,
                CustomHead {
                    hair: "C_H_zq_hair".into(),
                    ..CustomHead::default()
                },
            )]
            .into(),
        );
        let shown = &look(&dressed).head.custom.0[&1];
        assert_eq!(
            (shown.head.as_str(), shown.hair.as_str()),
            ("empty", "C_H_zq_hair")
        );
        assert_eq!(hat_mode(&dressed), Some(0));

        // A switch to class 0 writes f6 whole at the client's default head.
        let knight = PlayerProfile {
            active_class: 0,
            ..revenant.clone()
        };
        let delta = look(&knight).delta(&look(&revenant)).unwrap();
        let head = ComponentView::parse_delta(HEAD, delta.head.as_ref().unwrap()).unwrap();
        let Some(Val::Obj(current)) = head.get(0, 6) else {
            panic!("no f6 in {head:?}")
        };
        assert_eq!(
            model(&current, 0),
            Some(Val::Str("C_P_head_male_01".into()))
        );
        let mut official = vec![0x08, 0x10];
        official.extend(b"C_P_head_male_01\x18\x10C_P_hair_male_02\x28\x08C_P_eyes");
        official.extend([
            0x34, 0xff, 0xff, 0x3f, 0x3f, 0x44, 0xff, 0xe5, 0x8c, 0x33, 0x78, 0x04,
        ]);
        official.extend(b"Lady");
        let bytes = delta.head.unwrap();
        assert!(
            bytes.windows(official.len()).any(|at| at == official),
            "{bytes:02x?}"
        );
    }

    #[test]
    fn a_helmet_hides_the_face_and_an_unbound_piece_shows_nothing() {
        let mut profile = wearing(&[
            (slot_type::HAT, "equipment/zq_helm", 42),
            (slot_type::FACE, "equipment/zq_face", 43),
        ]);
        let helmet = look(&profile);
        assert!(helmet.face_hidden);
        assert_eq!(helmet.face_hide(), HELMET_HIDES_FACE);
        assert!(!helmet.parts.values().any(|part| part.point == "AP_face"));
        assert_eq!(
            helmet.head,
            Head {
                mode: 2,
                hat: "zq_helm.blueprint".into(),
                face: String::new(),
                class: 1,
                ..Head::default()
            }
        );
        profile.unbound.insert(slot_type::HAT);
        let unbound = look(&profile);
        assert!(!unbound.face_hidden);
        assert!(!unbound.parts.values().any(|part| part.point == "AP_hat"));
        assert_eq!(unbound.head.face, "zq_face.blueprint");
    }

    fn rig_delta(delta: &LookDelta) -> libretrv_entity::Patch {
        ComponentView::parse_delta(RIG, delta.rig.as_ref().unwrap())
            .unwrap()
            .patch(0, 1)
            .unwrap()
    }

    #[test]
    fn an_equip_an_unequip_and_a_swap_change_the_rig_in_place() {
        let bare = wearing(&[]);
        let hat = wearing(&[(slot_type::HAT, "equipment/zq_hat", 42)]);
        let helm = wearing(&[(slot_type::HAT, "equipment/zq_helm", 44)]);
        // On: one entry inserted at the hat's key with its blueprint, point and scale.
        let on = look(&hat).delta(&look(&bare)).unwrap();
        let parts = rig_delta(&on);
        assert_eq!(parts.count, 3);
        let [(4, Change::Replace(Val::Obj(part)))] = &parts.entries[..] else {
            panic!("{:?}", parts.entries);
        };
        let fields: Vec<u64> = (0..7).filter(|n| part.get(0, *n).is_some()).collect();
        assert_eq!(fields, [0, 1, 3]);
        assert!(parts.removed.is_empty());
        let head = ComponentView::parse_delta(HEAD, on.head.as_ref().unwrap()).unwrap();
        assert_eq!(head.get(0, 0), Some(Val::Int(1)));
        assert_eq!(head.get(0, 8), Some(Val::Str("zq_hat.blueprint".into())));
        assert_eq!(on.face_hide, None);
        // Another hat: replaced at the same key; a helmet hides the face it does not wear.
        let swap = look(&helm).delta(&look(&hat)).unwrap();
        let parts = rig_delta(&swap);
        assert_eq!(
            (parts.count, parts.entries.len(), parts.removed.len()),
            (3, 1, 0)
        );
        assert_eq!(parts.entries[0].0, 4);
        assert_eq!(swap.face_hide, Some(HELMET_HIDES_FACE));
        // Off: removed, the head's hat emptied.
        let off = look(&bare).delta(&look(&helm)).unwrap();
        let parts = rig_delta(&off);
        assert_eq!((parts.count, parts.removed), (2, vec![4]));
        let head = ComponentView::parse_delta(HEAD, off.head.as_ref().unwrap()).unwrap();
        assert_eq!(head.get(0, 8), Some(Val::Str(String::new())));
        assert_eq!(off.face_hide, Some(0));
        // Nothing changed, nothing goes; another skeleton goes whole.
        assert_eq!(look(&hat).delta(&look(&hat)).unwrap(), LookDelta::default());
        let mut other = look(&hat);
        other.skeleton = "zq_large.skeleton.gr2".into();
        let whole = other.delta(&look(&hat)).unwrap();
        let rig = ComponentView::parse(RIG, whole.rig.as_ref().unwrap()).unwrap();
        assert!(matches!(rig.get(0, 1), Some(Val::Map(parts)) if parts.len() == 3));
    }

    #[test]
    fn a_hidden_weapon_leaves_and_comes_back_at_its_keys() {
        let armed = wearing(&[(slot_type::WEAPON, "equipment/zq_pistols", 41)]);
        let riding = armed.clone().with_weapon_hidden(1);
        let off = look(&riding).delta(&look(&armed)).unwrap();
        assert_eq!(rig_delta(&off).removed, [0, 1, 2, 3]);
        let back = look(&armed).delta(&look(&riding)).unwrap();
        let parts = rig_delta(&back);
        let keys: Vec<u64> = parts.entries.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys, [0, 1, 2, 3]);
        // An effects point carries its point and effects alone; a part's mode goes with it.
        let fields = |key: usize| match &parts.entries[key].1 {
            Change::Replace(Val::Obj(part)) => (0..7)
                .filter(|n| part.get(0, *n).is_some())
                .collect::<Vec<u64>>(),
            other => panic!("{other:?}"),
        };
        assert_eq!(fields(1), [1, 2]);
        assert_eq!(fields(2), [0, 1, 4]);
        // A bit beyond the 17 the client tests hides nothing.
        let flagged = armed.clone().with_weapon_hidden(1 << 20);
        assert_eq!(look(&flagged), look(&armed));
    }

    #[test]
    fn a_style_shows_over_its_item_type_and_keeps_its_name() {
        let hat = wearing(&[(slot_type::HAT, "equipment/zq_hat", 42)]);
        let styled = hat.clone().with_styles(
            [(
                1,
                [(item_type::HAT, "ZQ_Crown.blueprint".to_owned())].into(),
            )]
            .into(),
        );
        let looks = looks();
        assert_eq!(
            looks.style("zq_crown.BLUEPRINT").map(Style::name),
            Some("ZQ_Crown.blueprint")
        );
        let shown = look(&styled);
        assert_eq!(shown.parts[&4].blueprint, "ZQ_Crown.blueprint");
        assert_eq!(shown.head.hat, "ZQ_Crown.blueprint");
        // The piece shows the style's name, description and model in its class's slot.
        let at = class_slot(1, slot_type::HAT).unwrap();
        let restyled = looks.restyled(&styled);
        assert_eq!(
            restyled.get(&at),
            Some(&Restyle {
                blueprint: "ZQ_Crown.blueprint".into(),
                name_key: "$ZQ_Crown.blueprint_name".into(),
                description_key: "$ZQ_Crown.blueprint_desc".into(),
            })
        );
        assert!(looks.restyled(&hat).is_empty());
        assert_eq!(
            looks.own_restyle(&styled, at).map(|own| own.blueprint),
            Some("zq_hat.blueprint".into())
        );
        let components = restyled[&at].components().unwrap();
        assert_eq!(
            components.iter().map(|(wire, _)| *wire).collect::<Vec<_>>(),
            [0x4a, 0x62]
        );
        // A style of another item type at that one is not shown.
        let wrong = hat
            .clone()
            .with_styles([(1, [(item_type::HAT, "zq_face.blueprint".to_owned())].into())].into());
        assert_eq!(look(&wrong).parts[&4].blueprint, "zq_hat.blueprint");
        // 0x1B6: 18 classes of 31 names; a change sends the class's element alone.
        let body = styles_body(&styled).unwrap().encode();
        let view = ComponentView::parse(STYLES, &body).unwrap();
        let Some(Val::List(classes)) = view.get(0, 0) else {
            panic!("no classes");
        };
        assert_eq!(classes.len(), CLASS_COUNT);
        let Val::Obj(class) = &classes[1] else {
            panic!("not an object");
        };
        let Some(Val::List(names)) = class.get(0, 0) else {
            panic!("no names");
        };
        assert_eq!(names.len(), STYLE_SLOTS);
        assert_eq!(
            names[item_type::HAT as usize],
            Val::Str("ZQ_Crown.blueprint".into())
        );
        // One class's element, the hat's name alone in it (na's form).
        let change = styles_change(&hat, &styled).unwrap().unwrap();
        let doc = libretrv_content::binfab::parse_sections_delta(&change);
        let Some(Value::VectorDelta { count, entries, .. }) = doc.sections[0].get(0) else {
            panic!("{:?}", doc.sections[0].get(0));
        };
        let [(1, Value::Object(class))] = &entries[..] else {
            panic!("{entries:?}");
        };
        assert_eq!(*count, CLASS_COUNT as u64);
        let Some(Value::VectorDelta { count, entries, .. }) = class.get(0) else {
            panic!("{class:?}");
        };
        assert_eq!(*count, STYLE_SLOTS as u64);
        let at: Vec<u64> = entries.iter().map(|(at, _)| *at).collect();
        assert_eq!(at, [item_type::HAT as u64]);
        assert_eq!(styles_change(&hat, &hat).unwrap(), None);
        assert!(looks.fits(1, item_type::HAT));
        assert!(!looks.fits(1, item_type::WEAPON_BOW));
    }
}
