//! The item catalog: what each item prefab of the install is, from the components an item made from
//! it carries.

use serde::{Deserialize, Serialize};

use super::activities::{ADVENTURE_SOURCE_COMPONENT, AdventureSource};
use super::effects::{TAGS_COMPONENT, boolean};
use super::enums::collection_type;
use super::plants::{INSTA_GROWER_COMPONENT, InstaGrower, WATERING_CAN_COMPONENT, WateringCan};
use super::recipes::{Collectable, Requirement, merged};
use super::stations::INTERACTION_REQUIREMENT_COMPONENT;
use super::upgrades::{Material, materials};
use crate::binfab::{self, Object, Value};
use crate::{Error, Install};

/// The item identity component (index 49): an entity prefab with it is an item.
pub const IDENTITY_COMPONENT: u64 = 0x62;

/// The collectable component (index 223): what an item unlocks when its player consumes it.
pub const COLLECTABLE_COMPONENT: u64 = 0x1BE;

/// A conveyance's mount data (index 80): every mount, magrider, wings and boat holds it.
pub const MOUNT_DATA_COMPONENT: u64 = 0xA0;

/// The lockbox component, `LockboxComponent` (index 241): what opens a lootbox and the loot tag
/// of each tier (on 299 items of 103-457).
pub const LOCKBOX_COMPONENT: u64 = 0x1E2;

/// The Club Card component (index 207): an item whose use names and makes a club of its type
/// (`item/clubcard` and `item/clubcard_storage` of 103-457; never sent, flags 0x3).
pub const CLUB_CARD_COMPONENT: u64 = 0x19E;

/// The terraformer component (index 169): an item whose use turns a club world's zone into its
/// objective, `scenario/objective/home/<x>` (section 1 field 0 on the 33 terraformers of
/// 103-475; the client's flow "Terraforming").
pub const TERRAFORMER_COMPONENT: u64 = 0x152;

/// The kind of club a Club Card makes, `KClubType` (0x19E section 1 field 0, 0 on
/// `item/clubcard`, 1 on `item/clubcard_storage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum ClubType {
    /// 0: a club with its own world to build in.
    World,
    /// 1: a vault club, whose world holds its chests and is not modifiable (wiki).
    Storage,
}

impl ClubType {
    /// The type of `KClubType` value `value`; `None` for another.
    #[must_use]
    pub fn from_value(value: i64) -> Option<Self> {
        match value {
            0 => Some(Self::World),
            1 => Some(Self::Storage),
            _ => None,
        }
    }

    /// Its `KClubType` value.
    #[must_use]
    pub fn value(self) -> u8 {
        match self {
            Self::World => 0,
            Self::Storage => 1,
        }
    }
}

/// The consumable component (index 398): an item its use alone uses up, spawning entities
/// (the ring boxes').
pub const CONSUMABLE_COMPONENT: u64 = 0x31C;

/// The coin component (index 254): a store page whose products the item lets its player pick one
/// of (on the class coins and the flask coin of 103-457).
pub const COIN_COMPONENT: u64 = 0x1FC;

/// The unlocker component (index 310): the store product the item grants (on 28 items of
/// 103-457: the Patron passes, the Credit Pouches, the expanders).
pub const UNLOCKER_COMPONENT: u64 = 0x26C;

/// The item decay component (index 472): when the server takes an item away.
pub const DECAY_COMPONENT: u64 = 0x3B0;

/// The channelled use of a key or a portal key (the 103-457 install: the Delve Shadowkey's and
/// the Moon Key's).
const CHANNEL_COMPONENT: u64 = 0x170;

/// A stat modifier, the exe's `ModData`. It's the records of 0x82 field 1, 0x2E2 field 0 and a
/// class level's field 2. It's also the entries of the stats' 0x0E field 1, which says how the
/// client applies them. Field 4, an int64 the recompute does not read, is left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Modifier {
    /// Field 0: the stat, an index of 0x0E field 0.
    pub stat: i64,
    /// Field 1: the operation (0 MultiplySum, 1 Add, 2 Set, 3 Nullify, 4 Multiply, 5 Minimum,
    /// 6 Maximum).
    pub op: i64,
    /// Field 2: the amount.
    pub amount: f32,
    /// Field 3: the label.
    pub label: String,
    /// Field 5: the context flags, 3 when absent (the class default).
    pub flags: i64,
    /// Field 6: in a Delve world, a modifier whose field 7 is 1 has its amount scaled by
    /// `(depth * field 6)^2` (`FUN_1408f27f0`).
    pub depth_factor: f32,
    /// Field 7: 1 to scale by depth (field 6).
    pub depth_mode: i64,
    /// Field 8: added to the scaled amount.
    pub added: f32,
}

impl Modifier {
    /// The `ModData` class's default flags; every other field defaults to 0 or empty.
    pub const DEFAULT_FLAGS: i64 = 3;

    /// Reads a `ModData` object; absent fields take the class's defaults.
    #[must_use]
    pub fn read(object: &Object<'_>) -> Self {
        Self {
            stat: int(object, 0).unwrap_or_default(),
            op: int(object, 1).unwrap_or_default(),
            amount: float(object, 2).unwrap_or_default(),
            label: text(object, 3),
            flags: int(object, 5).unwrap_or(Self::DEFAULT_FLAGS),
            depth_factor: float(object, 6).unwrap_or_default(),
            depth_mode: int(object, 7).unwrap_or_default(),
            added: float(object, 8).unwrap_or_default(),
        }
    }

    /// Reads every `ModData` object of a list field.
    #[must_use]
    pub fn read_list(object: &Object<'_>, number: u64) -> Vec<Self> {
        objects(object, number).map(Self::read).collect()
    }
}

/// How an item equips: component 0x82 (index 65).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Equip {
    /// Field 0: the slot type ([`super::slot_type`]). Prefabs that never equip keep the class
    /// default, 0, or write -1.
    pub slot_type: i64,
    /// Field 1: the stat modifiers the item gives while equipped, empty in equipment prefabs (gear
    /// gets its stats when it is made) and set in allies'.
    pub modifiers: Vec<Modifier>,
    /// Field 3: a power rank key ([`super::power_rank_key`]), 0 for none (`FUN_140760b50`).
    pub power_rank_key: i64,
    /// Field 4: the class the item is bound to, -1 for any (`FUN_140760c20`).
    pub class: i64,
}

/// Gear's rolls and level: component 0x100 (index 128).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Gear {
    /// Field 1: added to the rarity's level requirement (`FUN_140760c50`).
    pub level_requirement: i64,
    /// Field 3: how many secondary stats the piece has; another upgrade of the first kind needs
    /// it below 3 (`FUN_14078a5e0` case 0).
    pub upgrades: i64,
    /// Field 7: the item's level, 0 to 5. It scales gear's power rank
    /// (`FUN_14078aa90`).
    pub level: i64,
    /// Field 8: one `StatRollInfo` per rolled stat.
    pub rolls: Vec<StatRoll>,
    /// Field 9: a string the weapon's look copies into its effect parts (`FUN_1407c13f0`,
    /// `FUN_14077d8b0`), empty in every equipment prefab.
    pub effects: String,
    /// Field 11, default true: whether a piece above rarity 12 (Radiant1) is kept from trades and
    /// the market (`FUN_1407682e0` reads it).
    pub bound: bool,
}

/// One rolled stat of gear: a `StatRollInfo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatRoll {
    /// Field 0: the stat.
    pub stat: i64,
    /// Field 3: the operation of the stat's modifier, 1 (Add) in the prefabs.
    #[serde(default = "add_op")]
    pub op: i64,
    /// Field 7: the stat's boosts; another needs it below 2 (`FUN_14078a5e0` case 5), and
    /// their sum scales gear's power rank (`FUN_14078aa90`).
    pub boosts: i64,
    /// Field 8: the value at 0 stars (0 in the prefabs; the client's preview reads it so,
    /// `FUN_14078aa10`).
    pub value: f32,
    /// Field 9: the value at 5 stars (0 in the prefabs; as field 8).
    pub top: f32,
}

/// The operation Add, which a stored roll without one takes ([`StatRoll::op`]).
fn add_op() -> i64 {
    1
}

/// A look gear can wear: the exe's `EquipmentAppearance`, 0x1BA field 0, also the element of the
/// loot pools ([`super::AppearancePools`]). A banner's look names its prefab instead of a blueprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Appearance {
    /// Field 0: the model, a blueprint name; empty for a banner.
    pub blueprint: String,
    /// Field 1: the name key.
    pub name_key: String,
    /// Field 2: the description key.
    pub description_key: String,
    /// Field 3: the appearance type ([`super::appearance_type`]), -1 when absent (the class
    /// default).
    pub appearance_type: i64,
    /// Field 4: tags (`$CollectableTag_Gearcrafting`, ...).
    pub tags: Vec<String>,
    /// Field 6: a banner's prefab (`equipment/banner/<name>`), empty for others.
    pub prefab: String,
}

impl Appearance {
    /// Reads an appearance object.
    #[must_use]
    pub fn read(object: &Object<'_>) -> Self {
        Self {
            blueprint: text(object, 0),
            name_key: text(object, 1),
            description_key: text(object, 2),
            appearance_type: int(object, 3).unwrap_or(-1),
            tags: strings(object, 4),
            prefab: text(object, 6),
        }
    }
}

/// A part a conveyance attaches: the exe's `MountAccessory`, an element of 0xA0 s1
/// field 4. A dragon's cannon, for example, fills slot 29 at `AP_head`, standing in
/// for 17.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MountAccessory {
    /// Field 0 (default -1): the slot type it fills ([`super::slot_type`]).
    pub slot_type: i64,
    /// Field 1: the attach point.
    pub attach_point: String,
    /// Field 2: its prefab, empty for a boat's sail.
    pub prefab: String,
    /// Field 3 (default -1): the slot type it stands in for.
    pub stands_for: i64,
    /// Field 4 (default -1): the conveyance kind it works in, -1 for any. It's 2 on dragons
    /// and -1 on boats and cannon mounts.
    pub kind: i64,
}

/// The movement modifiers a conveyance gives for one conveyance kind: the exe's
/// `MountMovementMods`, an element of 0xA0 s1 field 6 (the layout and `FUN_140773030`). The
/// install's raptor has `{0: [Set 8 = 90 ground_movespeed]}`, the dragonfly wings' `{2: [Set 8 =
/// 100, Set 26 = 100]}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MountMovement {
    /// Field 0: the conveyance kind (0 on the ground, 1 a magrider's, 2 a glide, 3 afloat).
    pub kind: i64,
    /// Field 1: the modifiers (`ModData`), which the rider's own client adds to its stats.
    pub modifiers: Vec<Modifier>,
}

/// What owning a collectable grants: component 0x2E2 (index 369;
/// `FUN_14064c000`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CollectionBonus {
    /// Field 0: the modifiers.
    pub modifiers: Vec<Modifier>,
    /// Field 1, field 0: the power rank key, 0 for none.
    pub power_rank_key: i64,
    /// Field 1, field 1: the label of the power rank modifier.
    pub power_rank_label: String,
}

impl CollectionBonus {
    /// Whether it grants anything: some of the prefabs carry the component empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.modifiers.is_empty() && self.power_rank_key == 0
    }
}

/// A stat a gem may roll, and its weight: the exe's `WeightedStat`, an element of the gem's
/// `GemGenerationData` (0x2D2 field 3).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct WeightedStat {
    /// Field 0: the stat.
    pub stat: i64,
    /// Field 1: the operation of its modifier (0 MultiplySum, 1 Add, as in 0x82 field 1).
    pub op: i64,
    /// Field 2: its weight; 0 in every 103-457 gem for health regeneration.
    pub weight: f32,
}

/// The ability augment component of an empowered gem (index 0x95, [`Gem::augments`]).
pub const AUGMENT_COMPONENT: u64 = 0x12A;

/// A gem's definition: component 0x2D2 (index 361).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Gem {
    /// Field 0: the tier; a gem slot takes the tiers of its range (`FUN_140691180`).
    pub tier: i64,
    /// Field 1: the colours; a slot of a colour takes only a gem that lists it
    /// (`FUN_140683040`).
    pub colours: Vec<i64>,
    /// Field 2: the class the gem is bound to, -1 for any (`FUN_140691180`).
    pub class: i64,
    /// Field 4: the level, -1 when unset (the field's default), as in every 103-457 gem prefab.
    /// 0x2D2's vtable +0xC8 (`0x140682c00`) returns it, and the inventory's details show it
    /// as "Level n / highest" (`FUN_140327a50`, the highest from [`super::GemTiers`]).
    pub level: i64,
    /// Field 3, field 1: the stats the gem may roll, `GemGenerationData`'s first `WeightedStat`
    /// list. The install: the plain gems list physical and magic damage, maximum health and its
    /// percent, and health regeneration at weight 0. They also list critical hit and critical
    /// damage, and the cosmic empowered ones light too. The concentrated (Fierce) gems of
    /// `small/*_concat*` list just their three.
    pub pool: Vec<WeightedStat>,
    /// Field 3, field 3: a second list, only the Fierce gems' (the install: field 1's three
    /// entries and flat and percent health, light too on the cosmic ones; empty on every other
    /// gem). With field 1 it is what Reroll Stat counts ([`Gem::offered`]).
    pub more: Vec<WeightedStat>,
    /// The ability augments of an empowered gem, the prefab paths component 0x12A (index 0x95)
    /// names (`abilities/gems/adventurer_swap_bomb_to_bawk_bomb`).
    pub augments: Vec<String>,
}

impl Gem {
    /// Returns the stats that `GemGenerationData` fields 1 and 3 offer, each stat and operation
    /// once, in that order.
    #[must_use]
    pub fn offered(&self) -> Vec<WeightedStat> {
        let mut offered: Vec<WeightedStat> = Vec::new();
        for entry in self.pool.iter().chain(&self.more) {
            if !offered
                .iter()
                .any(|o| (o.stat, o.op) == (entry.stat, entry.op))
            {
                offered.push(*entry);
            }
        }
        offered
    }
}

/// A booster's data, component 0x2DE (index 367), which only the server reads (its fields
/// `{0, 1, 2 float, 3 int, 4 enum, 5 float}`, `FUN_1406828d0`). Its default is the component's:
/// no augment and both factors 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Booster {
    /// Field 5: the share of a gem stat's range a Gem Forge focus adds to each fraction of its
    /// roll. It's 0.025, 0.05 and 0.125 on the three foci, which the wiki gives as 2.5, 5 and
    /// 12.5 %. It's 0 on the other boosters.
    pub augment: f32,
    /// Field 2, 1 when unset: what a level-up booster multiplies a gem level's chance by.
    pub chance: f32,
    /// Field 1, 1 when unset: what it multiplies the chance of going two levels by.
    pub double: f32,
}

/// A lockbox, 0x1E2's second section (the exe's class `FUN_140224d00`): its rules and the
/// loot tags whose tables the server holds (`libretrv_world::lootbox`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lockbox {
    /// Field 0: the ways it opens, in file order; the client finds one by its kind.
    pub rules: Vec<UnlockRule>,
    /// Fields 1 to 3: the loot tag of the common, uncommon and rare tier, each list's first (one
    /// each on every box of 103-457).
    pub tiers: [String; 3],
}

/// One way a lockbox opens, 0x1E2's `UnlockRule` (`FUN_1406efcb0`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnlockRule {
    /// Field 5: how ([`super::lockbox_rule`]).
    pub kind: i64,
    /// Fields 0 and 1: the lowest and the highest tier it rolls, 0 common to 2 rare (the class's
    /// defaults 0 and 2 when unset).
    pub tiers: (i64, i64),
    /// Field 3: what an open takes, its `UnlockCost`s.
    pub costs: Vec<Material>,
    /// Field 6: a Karma rule's step per open.
    pub step: i64,
    /// Field 7: what a Patron's step is multiplied by, 0 for none. It's 2 on the gem boxes'
    /// "Karma Unlock Double Patron" rules (see `$Store_Patron_GemKarmaDetails`).
    pub patron: i64,
}

/// A stash's draw, 0x1BE's second section with field 5 set. It's one collectable its player
/// lacks, of the groups of field 6 in the collections of the kinds of field 7. That's how the
/// items' texts read: "Unlock a random ... you don't already have unlocked".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RandomUnlock {
    /// Field 6: the groups, by their collection names.
    pub groups: Vec<String>,
    /// Field 7: the kinds ([`super::collection_type`]).
    pub kinds: Vec<i64>,
}

impl Default for Booster {
    fn default() -> Self {
        Self {
            augment: 0.0,
            chance: 1.0,
            double: 1.0,
        }
    }
}

/// What an item gives through the store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum StoreItem {
    /// 0x1FC: a coin, and the category of the store page it opens.
    Coin(String),
    /// 0x26C: an unlocker, its product's category and its product.
    Unlocker {
        /// Field 0.
        category: String,
        /// Field 1.
        product: String,
    },
}

/// One rule of 0x3B0 field 5, a `quantitydecay` held in a `polymorphicobject`, its fields in the
/// held object's f1 (the serializers `FUN_1406ea3d0` and `FUN_1406ea670`, the 875 rules of
/// 103-457).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DecayRule {
    /// Field 3: the `KDecayableType`, the clock it runs on (`libretrv_world`'s decay).
    pub kind: i64,
    /// Field 1 (default 1): how long, in its kind's unit: seconds, or resets for the daily and
    /// weekly kinds.
    pub duration: f32,
    /// Field 0 (default 1, which no rule of 103-457 changes): how many a firing takes, -1 the
    /// whole stack.
    pub quantity: i64,
    /// Field 4: an Event rule's (kind 6) schedule event id (264 rules of 103-475, e.g.
    /// `november2026_event_reward`); `None` when empty.
    pub event: Option<String>,
}

impl DecayRule {
    fn read(rule: &Value<'_>) -> Option<Self> {
        let rule = rule.as_sections()?.first()?;
        let held = rule.get(1)?.as_object()?;
        let quantity = text(rule, 0).eq_ignore_ascii_case("quantitydecay");
        quantity.then(|| Self {
            kind: int(held, 3).unwrap_or(-1),
            duration: float(held, 1).unwrap_or(1.0),
            quantity: int(held, 0).unwrap_or(1),
            event: Some(text(held, 4)).filter(|event| !event.is_empty()),
        })
    }
}

/// The tome component (index 322), on the 75 tomes of `collections/tome` and the 18 auto-use
/// leaflets (103-457).
pub const TOME_COMPONENT: u64 = 0x284;

/// A reliquary's component (the `item/reliquary/*` prefabs).
pub const RELIQUARY_COMPONENT: u64 = 0x386;

/// The badge component (index 299), on every badge prefab but the 37 tips (103-457).
pub const BADGE_COMPONENT: u64 = 0x256;

/// The dragon soul component (index 301), on the dragon souls.
pub const DRAGON_SOUL_COMPONENT: u64 = 0x25a;

/// An experience coin's component: section 1 f0 the class experience its use gives, f4 the class
/// level it is for below (0 any). The 103-457 files: the Minor Experience Coin's 10,000 and 0,
/// "Grants enough experience to take a class from level 1 to 10!" The use's test is
/// `FUN_1406765c0`.
pub const EXPERIENCE_COIN_COMPONENT: u64 = 0x2e0;

/// An experience coin (0x2E0 section 1, [`EXPERIENCE_COIN_COMPONENT`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ExperienceCoin {
    /// f0: the experience its use gives the active class.
    pub experience: i64,
    /// f4: a use needs the active class below this level, and the top level at it or above;
    /// 0 or less, any level (`FUN_1406765c0`).
    pub below_level: i64,
}

/// A title item's component (index 1033). Section 1 f0 is the titles its use gives. f1 is
/// whether it gives one of those the player lacks, drawn, rather than all. f2 is that a use
/// giving nothing new is refused, and f3 and f4 a particle and a sound. The 475 install has 160
/// such items of the 349 `item/consumable/titles/*`. The server's use is `FUN_1405e81a0`.
pub const TITLE_ITEM_COMPONENT: u64 = 0x812;

/// The item core 0x68 (registry index 52): field 4 is [`ItemDef::delve_usable`].
const ITEM_CORE_COMPONENT: u64 = 0x68;

/// Where the title items lie ([`TITLE_ITEM_COMPONENT`]).
const TITLE_ITEMS: &str = "item/consumable/titles/";

/// What a title item's use gives ([`TITLE_ITEM_COMPONENT`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TitleItem {
    /// The titles, by the TitleService's id.
    pub titles: Vec<String>,
    /// Whether a use gives one of them, drawn, rather than all.
    pub one: bool,
    /// Whether it carries the 0x812 that the use's answers name; false for an item of the title of
    /// its name alone.
    pub answered: bool,
}

/// The broadcast item component, 0x1F0 ([`BroadcastItem`]).
pub const BROADCAST_COMPONENT: u64 = 0x1f0;

/// A broadcast item's 0x1F0 section 1, the phones (the 103-457 exe: the shared class
/// `0x140631dc0`, its enum table `KBroadcastType` at `0x141355560`; the install's 10
/// `item/broadcast_*`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BroadcastItem {
    /// f0, its `KBroadcastType`: [`BroadcastItem::FREE_FORM`] to [`BroadcastItem::PINZO`]. The
    /// client asks for a line of text for a free-form one and for a friend for the friend, fish
    /// and Pinzo ones (`FUN_140211870`).
    pub kind: i64,
    /// f1, the line's colour, red, green and blue of 0 to 255.
    pub colour: [u8; 3],
    /// f2: the Trove Mastery Rank its use asks (20 on all but the PvP ones, 1 there).
    pub mastery: i64,
    /// f3: the line's text key; empty on the free-form ones.
    pub key: String,
    /// f4: the portal it places (`placeable/portal/pvp_interactive` on all).
    pub portal: String,
}

impl BroadcastItem {
    /// `FreeForm`: Proclaim-a-Phone, `BroadcastMessage (string)`.
    pub const FREE_FORM: i64 = 0;
    /// `FriendPhone`: Heart-a-Phone, `BroadcastForFriend (int64)`.
    pub const FRIEND: i64 = 1;
    /// `ClubPhone`: Club Phone, `BroadcastForClub ()`.
    pub const CLUB: i64 = 2;
    /// `PVPPortal`: PVP-a-Phone, `BroadcastPVPPortal ()`.
    pub const PVP_PORTAL: i64 = 3;
    /// `FishPhone`: Fishy-Phone, `BroadcastForFriend (int64)`.
    pub const FISH: i64 = 4;
    /// `PinzoPhone`: Hart-a-Phone, `BroadcastForFriend (int64)`.
    pub const PINZO: i64 = 5;

    fn read(section: &Object<'_>) -> Self {
        // A float of 0 to 255 to its byte; the cast saturates.
        let channel = |value: f32| value.round() as u8;
        let colour = super::effects::floats(section, 1, [0.0; 3]);
        Self {
            kind: int(section, 0).unwrap_or_default(),
            colour: colour.map(channel),
            mastery: int(section, 2).unwrap_or_default(),
            key: text(section, 3),
            portal: text(section, 4),
        }
    }

    /// Its colour as the broadcast lines carry it: red, green and blue in the top three bytes, the
    /// lowest 0. The client's handlers read the bytes so; the Heart-a-Phone's 224, 72, 85 is
    /// -532130560.
    #[must_use]
    pub fn packed_colour(&self) -> i32 {
        let [red, green, blue] = self.colour;
        i32::from_be_bytes([red, green, blue, 0])
    }
}

/// What fills a tome or a leaflet, and what a fill pays (0x284).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TomeDef {
    /// Field 0: the charge a fill takes (default 20,000).
    pub cap: u32,
    /// Field 1: whether a fill puts it to sleep until the week's turn.
    pub legendary: bool,
    /// Field 5: the key of the claim a fill pays (`prefabs/claim/tome.binfab`).
    pub reward: String,
}

/// One item prefab.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ItemDef {
    /// The prefab path relative to `prefabs/`, without the extension, as an item made from it
    /// names it (e.g. `equipment/axe_purity`).
    pub path: String,
    /// The entity kind of the prefab: 0x36, or 0x4E for some items. Consumables, lootboxes and
    /// sails are among them, each with the transform 0x2E.
    pub kind: u8,
    /// The components the prefab carries, in file order.
    pub components: Vec<u64>,
    /// 0x62 field 1: the name key.
    pub name_key: String,
    /// 0x62 field 5: the description key.
    pub description_key: String,
    /// 0x62 field 2: the display category, which picks the inventory an added item goes to
    /// (`FUN_1408d4bd0`).
    pub category: String,
    /// 0x62 field 8: whether stacks of the item merge. A count joins a slot's stack only when its
    /// item is stackable and the same item (`FUN_140744a60`, `FUN_140745600`, `FUN_140768410`).
    pub stackable: bool,
    /// 0x62 field 9: the rarity ([`super::item_rarity`]).
    pub rarity: i64,
    /// 0x62 field 14, default true: whether the item may trade and be listed. It's the first
    /// test of the client's own (`FUN_1407682e0`). About half the `item/` prefabs may, flux
    /// among them; no currency-bag item or gem may. The `_notrade` suffix isn't the rule.
    pub tradable: bool,
    /// 0x62 field 17: a rarity that overrides field 9, -1 for none (`FUN_140768630`). Gear's
    /// power rank reads field 9 itself (`FUN_14078aa90`).
    pub rarity_override: i64,
    /// 0x62 field 10: the item type ([`super::item_type`]), -1 for none.
    pub item_type: i64,
    /// 0x4A field 0: the model, a blueprint name.
    pub blueprint: Option<String>,
    /// 0x324 field 0: the blueprint a framework item builds where it is placed
    /// (`frameworks/FW_*.blueprint`; build 457, the client's framework tool `FUN_1401330b0`).
    pub framework: Option<String>,
    /// 0x64 section 1 field 4: where the item may be placed, the client's rule bits (build 457
    /// `FUN_14080cc40`; 0 for none).
    pub placement_rules: i64,
    /// 0x82: how it equips.
    pub equip: Option<Equip>,
    /// 0x100: gear's rolls and level.
    pub gear: Option<Gear>,
    /// 0x1BA field 0: the look the item was made with.
    pub appearance: Option<Box<Appearance>>,
    /// 0x9A field 0: an ally's NPC prefab (`collections/pet/<name>_npc`).
    pub ally_npc: Option<String>,
    /// 0xA0 section 1 field 3: the abilities a conveyance gives its rider, prefab paths
    /// (`abilities/equipment/mount_block_harvester` on mounts; none on most boats).
    pub riding_abilities: Vec<String>,
    /// 0xA0 section 1 field 4: a conveyance's accessories, in file order.
    pub accessories: Vec<MountAccessory>,
    /// 0xA0 section 1 field 5: the conveyance kinds it moves as (`[0]` on a mount, `[2]` on
    /// wings; `FUN_140771060` reads it).
    pub conveyance_kinds: Vec<i64>,
    /// 0x68 field 4: delve usable, a ride a private or challenge delve lets through. The
    /// equipment's check `FUN_1407c1f50` reads the item core's flag, and the collections window
    /// then adds `$DelveUsable_Identifier`. The Delve Usable upgrade sets it (`FUN_1407c0770`).
    /// 103-459: 94 mount and wings prefabs have it. Among them are the Delevants, the Balelight
    /// Flier and the Abyssal Paragon Wings, whose texts say "Usable in Private and Challenge
    /// Delves".
    pub delve_usable: bool,
    /// 0xA0 section 1 field 6: its movement modifiers, per conveyance kind.
    pub movement: Vec<MountMovement>,
    /// 0xD4 fields 0 and 1: its tags (a hull's `galleon` or `clipper`).
    pub tags: Vec<String>,
    /// 0x10E section 1 field 2: the effects its use puts on (a donation's drop, the
    /// `item/consumable/donation/*` prefabs).
    pub use_effects: Vec<String>,
    /// 0x2E2: what owning the collectable grants.
    pub collection_bonus: Option<Box<CollectionBonus>>,
    /// 0x2D2: a gem's tier, colours, class and level.
    pub gem: Option<Box<Gem>>,
    /// 0x1BE field 8: the recipes the item teaches, the keys of its collectables of kind Recipe
    /// (602 items of 103-457, 827 keys, 794 of them distinct).
    pub teaches: Vec<String>,
    /// 0x1BE field 8: every collectable the item unlocks when used, [`ItemDef::teaches`]' among
    /// them (3,343 items of 103-457).
    pub unlocks: Vec<Collectable>,
    /// 0x1BE field 9: whether a use unlocks one of [`ItemDef::unlocks`] alone, drawn (field;
    /// the Golden Dragon Effigy's text says one of its dragons).
    pub unlock_one: bool,
    /// 0x1BE fields 5 to 7: a stash's draw.
    pub random_unlock: Option<Box<RandomUnlock>>,
    /// 0x1DE: what its player must meet to use it (the gardening tomes' profession).
    pub requirements: Vec<Requirement>,
    /// 0x170 section 1 field 0: how long its use channels, in seconds (a key's, 2.0).
    pub channel: Option<f64>,
    /// 0x1BE: the collection type the Loot Collector routes a collectable by (`FUN_1405ad700`). A
    /// stash's is its field 10, else the first kind it draws ([`RandomUnlock::kinds`],
    /// `FUN_14064caf0`). Any other's is its first collectable's, -1 when it lists none. `None` for
    /// an item that is no collectable.
    pub collection: Option<i64>,
    /// 0x370: the length of field 1, the Loot Collector's level of an item with
    /// it. `FUN_1405ad700` counts a list of 32-byte entries, probably field 1.
    pub slot_count: Option<i64>,
    /// 0x370 field 0: the upgrade tree its unlocks follow (`super::upgrade_trees`), a module's
    /// or a geode companion's; `None` without one.
    pub upgrade_tree: Option<String>,
    /// 0x62 field 20: the rarity the Loot Collector's lock default reads before field 9, -1 for
    /// none (`FUN_140768d80`, `[rdi+0x3f8]`).
    pub lock_rarity: i64,
    /// 0x2DE: a booster's data.
    pub booster: Option<Booster>,
    /// 0x1E2: a lockbox's rules and tags.
    pub lockbox: Option<Box<Lockbox>>,
    /// 0x19E section 1 field 0: the club a Club Card makes.
    pub club_card: Option<ClubType>,
    /// 0x152 section 1 field 0: the objective a terraformer turns a club world's zone into.
    pub terraform: Option<String>,
    /// 0x31C section 1 field 0, never sent: probably the entities its use spawns (a
    /// ring box's `<box>_loot_effect`, whose tag names its ring).
    pub spawns: Vec<String>,
    /// 0x31C section 1 field 4: the tags of the effects its use replaces, for which the client
    /// asks first, `$EffectConsumable_Confirm`, when its player holds one (103-475
    /// `0x1406a5710`, `0x140143160`); the install's 16 baits name `fishingbait`.
    pub replaces: Vec<String>,
    /// 0x1FC or 0x26C section 1: what it gives through the store.
    pub store_item: Option<StoreItem>,
    /// 0x3B0 field 5: its decay rules, in file order.
    pub decay: Vec<DecayRule>,
    /// 0x3AE: a watering can's use.
    pub watering: Option<WateringCan>,
    /// 0x1C6: the Insta-Grower's use.
    pub insta_grower: Option<InstaGrower>,
    /// 0x284: a tome's or a leaflet's fill.
    pub tome: Option<TomeDef>,
    /// 0x386 section 1 field 0: the charge a reliquary holds when full (the
    /// `item/reliquary/*` prefabs: 15 to 500).
    pub reliquary: Option<u32>,
    /// 0x364, or 0x386 section 0: an egg's or a reliquary's loot timer ([`super::LootTimer`]).
    pub timer: Option<Box<super::LootTimer>>,
    /// 0x37A: an Accelerite's time reduction ([`super::Hastener`]).
    pub hastener: Option<super::Hastener>,
    /// 0x256 fields 0 and 1: a badge prefab's group and rank ([`super::BadgeTable`]).
    pub badge: Option<(String, i64)>,
    /// 0x256 fields 2 and 3: what owning the badge grants, its `ModData` and a `KPowerRank` key,
    /// the power rank modifier's label empty. `None` when it grants nothing (the authority's
    /// `FUN_14064ded0` with `FUN_14060fa20` and `FUN_14060f470`). 103-475: the eight Dragon
    /// Ascension tops, each `Dragon`, 500.
    pub badge_bonus: Option<Box<CollectionBonus>>,
    /// 0x25A section 1 fields 0 and 1: the dragon a soul counts for and the souls it adds
    /// (the 16 `item/dragon/soul_*`).
    pub dragon_soul: Option<(i64, i64)>,
    /// 0x2E0: an experience coin.
    pub experience_coin: Option<ExperienceCoin>,
    /// The titles its use gives ([`TITLE_ITEM_COMPONENT`]).
    pub title_item: Option<TitleItem>,
    /// 0x1F0: a broadcast item, a phone.
    pub broadcast: Option<Box<BroadcastItem>>,
    /// 0x336: an adventure crystal's adventure, which its use accepts and takes the item.
    /// `FUN_1405f6130`: the local player's begin on an item holding 0x336 requests its offer with
    /// the item's id whatever its 0x62 f23. The branch that destroys it tests f23. The f23-clear
    /// fishing and Good Karma crystals are probably taken too, each sold 1 a day.
    pub adventure: Option<Box<AdventureSource>>,
    /// Sent whole, with an empty path: an item no install prefab holds, which the server makes
    /// (every official ring came so). False for every prefab of the install.
    pub whole: bool,
    /// Used the moment it reaches a player, never held: no field of the install says so, the
    /// world's data does (libretrv-world's `used_on_grant`). False as read.
    pub used_on_grant: bool,
}

impl ItemDef {
    /// An item at `path` with nothing set: the identity component alone, kind 0x36, rarity
    /// Common, no override and no item type (for tests and hand-made catalogs).
    #[must_use]
    pub fn new(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            kind: 0x36,
            components: vec![IDENTITY_COMPONENT],
            name_key: String::new(),
            description_key: String::new(),
            category: String::new(),
            stackable: false,
            rarity: 0,
            tradable: true,
            rarity_override: -1,
            item_type: -1,
            blueprint: None,
            framework: None,
            placement_rules: 0,
            equip: None,
            gear: None,
            appearance: None,
            ally_npc: None,
            riding_abilities: Vec::new(),
            accessories: Vec::new(),
            conveyance_kinds: Vec::new(),
            delve_usable: false,
            movement: Vec::new(),
            tags: Vec::new(),
            use_effects: Vec::new(),
            collection_bonus: None,
            gem: None,
            teaches: Vec::new(),
            unlocks: Vec::new(),
            unlock_one: false,
            random_unlock: None,
            requirements: Vec::new(),
            channel: None,
            collection: None,
            slot_count: None,
            upgrade_tree: None,
            lock_rarity: -1,
            booster: None,
            lockbox: None,
            club_card: None,
            terraform: None,
            spawns: Vec::new(),
            replaces: Vec::new(),
            store_item: None,
            decay: Vec::new(),
            watering: None,
            insta_grower: None,
            tome: None,
            reliquary: None,
            timer: None,
            hastener: None,
            badge: None,
            badge_bonus: None,
            dragon_soul: None,
            experience_coin: None,
            title_item: None,
            broadcast: None,
            adventure: None,
            whole: false,
            used_on_grant: false,
        }
    }

    /// The rarity that counts: field 17 when it is not -1, else field 9 (`FUN_140768630`).
    #[must_use]
    pub fn effective_rarity(&self) -> i64 {
        if self.rarity_override == -1 {
            self.rarity
        } else {
            self.rarity_override
        }
    }

    /// Whether the prefab carries a component.
    #[must_use]
    pub fn has(&self, component: u64) -> bool {
        self.components.contains(&component)
    }
}

/// Reads an item prefab (a whole `.binfab` entity file) at `path` (relative to `prefabs/`, no
/// extension). `None` when it is not an entity or has no identity component.
#[must_use]
pub fn item_def(path: &str, prefab: &[u8]) -> Option<ItemDef> {
    let entity = binfab::parse_entity(prefab).ok()?;
    let identity = component(&entity, IDENTITY_COMPONENT, |o| ItemDef {
        name_key: text(o, 1),
        category: text(o, 2),
        description_key: text(o, 5),
        stackable: int(o, 8).is_some_and(|v| v != 0),
        rarity: int(o, 9).unwrap_or_default(),
        tradable: int(o, 14).is_none_or(|v| v != 0),
        item_type: int(o, 10).unwrap_or(-1),
        rarity_override: int(o, 17).unwrap_or(-1),
        lock_rarity: int(o, 20).unwrap_or(-1),
        ..ItemDef::new(path)
    })?;
    let unlocks: Vec<Collectable> = (entity.component(COLLECTABLE_COMPONENT))
        .map(|body| objects(&merged(body), 8).map(Collectable::read).collect())
        .unwrap_or_default();
    let second = |kind| {
        let body = entity.component(kind)?;
        binfab::parse_sections(body).sections.get(1).cloned()
    };
    let sections = |kind| entity.component(kind).map(binfab::parse_sections);
    let conveyance = second(MOUNT_DATA_COMPONENT);
    Some(ItemDef {
        kind: entity.kind,
        components: entity.components.iter().map(|(kind, _)| *kind).collect(),
        blueprint: component(&entity, 0x4a, |o| text(o, 0)),
        framework: component(&entity, 0x324, |o| text(o, 0)).filter(|path| !path.is_empty()),
        placement_rules: second(0x64)
            .and_then(|placement| int(&placement, 4))
            .unwrap_or_default(),
        equip: component(&entity, 0x82, |o| Equip {
            slot_type: int(o, 0).unwrap_or_default(),
            modifiers: Modifier::read_list(o, 1),
            power_rank_key: int(o, 3).unwrap_or_default(),
            class: int(o, 4).unwrap_or(-1),
        }),
        gear: component(&entity, 0x100, |o| Gear {
            level_requirement: int(o, 1).unwrap_or_default(),
            upgrades: int(o, 3).unwrap_or_default(),
            level: int(o, 7).unwrap_or_default(),
            rolls: objects(o, 8)
                .map(|roll| StatRoll {
                    stat: int(roll, 0).unwrap_or_default(),
                    op: int(roll, 3).unwrap_or(1),
                    boosts: int(roll, 7).unwrap_or_default(),
                    value: float(roll, 8).unwrap_or_default(),
                    top: float(roll, 9).unwrap_or_default(),
                })
                .collect(),
            effects: text(o, 9),
            bound: int(o, 11).is_none_or(|v| v != 0),
        }),
        appearance: component(&entity, 0x1ba, |o| {
            o.get(0).and_then(Value::as_object).map(Appearance::read)
        })
        .flatten()
        .map(Box::new),
        ally_npc: component(&entity, 0x9a, |o| text(o, 0)),
        riding_abilities: conveyance
            .as_ref()
            .map(|conveyance| strings(conveyance, 3))
            .unwrap_or_default(),
        conveyance_kinds: conveyance
            .as_ref()
            .and_then(|conveyance| conveyance.items(5))
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_zigzag)
            .collect(),
        delve_usable: component(&entity, ITEM_CORE_COMPONENT, |o| int(o, 4))
            .flatten()
            .is_some_and(|usable| usable != 0),
        movement: conveyance
            .as_ref()
            .map(|conveyance| {
                objects(conveyance, 6)
                    .map(|kind| MountMovement {
                        kind: int(kind, 0).unwrap_or_default(),
                        modifiers: Modifier::read_list(kind, 1),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        accessories: conveyance
            .map(|conveyance| {
                objects(&conveyance, 4)
                    .map(|part| MountAccessory {
                        slot_type: int(part, 0).unwrap_or(-1),
                        attach_point: text(part, 1),
                        prefab: text(part, 2),
                        stands_for: int(part, 3).unwrap_or(-1),
                        kind: int(part, 4).unwrap_or(-1),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        use_effects: second(0x10E)
            .map(|cast| strings(&cast, 2))
            .unwrap_or_default(),
        tags: component(&entity, TAGS_COMPONENT, |o| {
            [strings(o, 0), strings(o, 1)].concat()
        })
        .unwrap_or_default(),
        collection_bonus: component(&entity, 0x2e2, |o| {
            let power_rank = o.get(1).and_then(Value::as_object);
            CollectionBonus {
                modifiers: Modifier::read_list(o, 0),
                power_rank_key: power_rank.and_then(|p| int(p, 0)).unwrap_or_default(),
                power_rank_label: power_rank.map(|p| text(p, 1)).unwrap_or_default(),
            }
        })
        .map(Box::new),
        gem: component(&entity, 0x2d2, |o| Gem {
            tier: int(o, 0).unwrap_or_default(),
            colours: o
                .items(1)
                .unwrap_or_default()
                .iter()
                .filter_map(Value::as_zigzag)
                .collect(),
            class: int(o, 2).unwrap_or(-1),
            level: int(o, 4).unwrap_or(-1),
            pool: weighted_stats(o, 1),
            more: weighted_stats(o, 3),
            augments: entity
                .component(AUGMENT_COMPONENT)
                .map(|body| {
                    binfab::harvest_strings_from(body, 0, 4)
                        .into_iter()
                        .map(|found| found.text.into_owned())
                        .filter(|text| text.starts_with("abilities/"))
                        .collect()
                })
                .unwrap_or_default(),
        })
        .map(Box::new),
        teaches: (unlocks.iter())
            .filter(|collectable| collectable.kind == collection_type::RECIPE)
            .map(|collectable| collectable.key.clone())
            .collect(),
        unlocks,
        unlock_one: (entity.component(COLLECTABLE_COMPONENT))
            .is_some_and(|body| int(&merged(body), 9).is_some_and(|set| set != 0)),
        random_unlock: second(COLLECTABLE_COMPONENT)
            .filter(|unlock| boolean(unlock, 5, false))
            .map(|unlock| RandomUnlock {
                groups: strings(&unlock, 6),
                kinds: unlock
                    .items(7)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::as_zigzag)
                    .collect(),
            })
            .map(Box::new),
        requirements: entity
            .component(INTERACTION_REQUIREMENT_COMPONENT)
            .map(Requirement::list)
            .unwrap_or_default(),
        channel: second(CHANNEL_COMPONENT).and_then(|channel| channel.get(0)?.as_f64()),
        collection: entity.component(COLLECTABLE_COMPONENT).map(|body| {
            let collectable = merged(body);
            let kind = if boolean(&collectable, 5, false) {
                let own = int(&collectable, 10).filter(|&kind| kind != collection_type::NONE);
                own.or_else(|| collectable.items(7)?.first()?.as_zigzag())
            } else {
                let mut listed = objects(&collectable, 8).map(Collectable::read);
                listed.next().map(|first| first.kind)
            };
            kind.unwrap_or(collection_type::NONE)
        }),
        slot_count: component(&entity, 0x370, |o| {
            i64::try_from(o.items(1).map_or(0, <[_]>::len)).unwrap_or(i64::MAX)
        }),
        upgrade_tree: component(&entity, 0x370, |o| text(o, 0)).filter(|tree| !tree.is_empty()),
        booster: component(&entity, 0x2de, |o| Booster {
            augment: float(o, 5).unwrap_or_default(),
            chance: float(o, 2).unwrap_or(1.0),
            double: float(o, 1).unwrap_or(1.0),
        }),
        lockbox: second(LOCKBOX_COMPONENT)
            .map(|lockbox| Lockbox {
                rules: objects(&lockbox, 0)
                    .map(|rule| UnlockRule {
                        kind: int(rule, 5).unwrap_or_default(),
                        tiers: (int(rule, 0).unwrap_or(0), int(rule, 1).unwrap_or(2)),
                        costs: materials(rule, 3),
                        step: int(rule, 6).unwrap_or_default(),
                        patron: int(rule, 7).unwrap_or_default(),
                    })
                    .collect(),
                tiers: [1, 2, 3].map(|field| {
                    strings(&lockbox, field)
                        .into_iter()
                        .next()
                        .unwrap_or_default()
                }),
            })
            .map(Box::new),
        club_card: second(CLUB_CARD_COMPONENT)
            .and_then(|card| ClubType::from_value(int(&card, 0).unwrap_or_default())),
        terraform: second(TERRAFORMER_COMPONENT)
            .map(|terraformer| text(&terraformer, 0))
            .filter(|objective| !objective.is_empty()),
        spawns: second(CONSUMABLE_COMPONENT).map_or_else(Vec::new, |used| strings(&used, 0)),
        replaces: second(CONSUMABLE_COMPONENT).map_or_else(Vec::new, |used| strings(&used, 4)),
        store_item: second(COIN_COMPONENT)
            .map(|coin| StoreItem::Coin(text(&coin, 0)))
            .or_else(|| {
                second(UNLOCKER_COMPONENT).map(|unlocker| StoreItem::Unlocker {
                    category: text(&unlocker, 0),
                    product: text(&unlocker, 1),
                })
            }),
        decay: component(&entity, DECAY_COMPONENT, |o| {
            let rules = o.items(5).unwrap_or_default();
            rules.iter().filter_map(DecayRule::read).collect()
        })
        .unwrap_or_default(),
        watering: sections(WATERING_CAN_COMPONENT).map(|doc| WateringCan::read(&doc)),
        insta_grower: sections(INSTA_GROWER_COMPONENT).map(|doc| InstaGrower::read(&doc)),
        tome: component(&entity, TOME_COMPONENT, |o| TomeDef {
            cap: int(o, 0)
                .and_then(|cap| u32::try_from(cap).ok())
                .unwrap_or(20_000),
            legendary: boolean(o, 1, false),
            reward: text(o, 5),
        }),
        reliquary: second(RELIQUARY_COMPONENT)
            .and_then(|own| int(&own, 0))
            .and_then(|required| u32::try_from(required).ok()),
        timer: super::timed_loot::timer(&entity).map(Box::new),
        hastener: super::timed_loot::hastener(&entity),
        badge: component(&entity, BADGE_COMPONENT, |o| {
            (text(o, 0), int(o, 1).unwrap_or_default())
        }),
        badge_bonus: component(&entity, BADGE_COMPONENT, |o| CollectionBonus {
            modifiers: Modifier::read_list(o, 2),
            power_rank_key: int(o, 3).unwrap_or_default(),
            power_rank_label: String::new(),
        })
        .filter(|bonus| !bonus.is_empty())
        .map(Box::new),
        dragon_soul: second(DRAGON_SOUL_COMPONENT).map(|soul| {
            (
                int(&soul, 0).unwrap_or_default(),
                int(&soul, 1).unwrap_or(1),
            )
        }),
        experience_coin: second(EXPERIENCE_COIN_COMPONENT).map(|coin| ExperienceCoin {
            experience: int(&coin, 0).unwrap_or_default(),
            below_level: int(&coin, 4).unwrap_or_default(),
        }),
        title_item: second(TITLE_ITEM_COMPONENT)
            .map(|titles| TitleItem {
                titles: strings(&titles, 0),
                one: boolean(&titles, 1, false),
                answered: true,
            })
            .or_else(|| {
                let name = path.strip_prefix(TITLE_ITEMS)?;
                Some(TitleItem {
                    titles: vec![name.to_owned()],
                    ..TitleItem::default()
                })
            }),
        broadcast: second(BROADCAST_COMPONENT).map(|phone| Box::new(BroadcastItem::read(&phone))),
        adventure: sections(ADVENTURE_SOURCE_COMPONENT)
            .map(|doc| AdventureSource::read(&doc.sections))
            .filter(|source| !source.pool.is_empty())
            .map(Box::new),
        ..identity
    })
}

/// Reads the first section of a component the entity carries (an empty one when its body has
/// none, so absent fields take their defaults); `None` when it lacks the component.
fn component<T>(
    entity: &binfab::Entity<&[u8]>,
    kind: u64,
    read: impl FnOnce(&Object<'_>) -> T,
) -> Option<T> {
    let doc = binfab::parse_sections(entity.component(kind)?);
    let empty = Object::default();
    Some(read(doc.root().unwrap_or(&empty)))
}

/// The item prefabs of an install, sorted by path.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ItemCatalog {
    /// The items, sorted by path (ASCII case ignored) and unique.
    pub items: Vec<ItemDef>,
}

impl ItemCatalog {
    /// Reads every entity prefab under `prefabs/` with the identity component, inflating each
    /// archive once. Prefabs that do not parse are skipped.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut items = Vec::new();
        for (entry, data) in install.scan(install.entries("prefabs/**.binfab")?) {
            let data = data?;
            let Some(path) = entry
                .path()
                .strip_prefix("prefabs/")
                .and_then(|path| path.strip_suffix(".binfab"))
            else {
                continue;
            };
            items.extend(item_def(path, &data));
        }
        Ok(Self::from_items(items))
    }

    /// A catalog of these items, sorted, the first of a path kept.
    #[must_use]
    pub fn from_items(mut items: Vec<ItemDef>) -> Self {
        items.sort_by(|a, b| folded_cmp(&a.path, &b.path));
        items.dedup_by(|a, b| a.path.eq_ignore_ascii_case(&b.path));
        // A list grown item by item has room for up to twice as many, at about 1 KB each.
        items.shrink_to_fit();
        Self { items }
    }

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
    pub fn get(&self, path: &str) -> Option<&ItemDef> {
        self.items
            .binary_search_by(|item| folded_cmp(&item.path, path))
            .ok()
            .and_then(|at| self.items.get(at))
    }

    /// The item at `path` (ASCII case ignored), to change it in place (a world's data over the
    /// install's).
    pub fn get_mut(&mut self, path: &str) -> Option<&mut ItemDef> {
        let at = (self
            .items
            .binary_search_by(|item| folded_cmp(&item.path, path)))
        .ok()?;
        self.items.get_mut(at)
    }

    /// The items whose path starts with `prefix` (ASCII case ignored), in path order.
    pub fn under<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a ItemDef> {
        self.items.iter().filter(move |item| {
            item.path
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        })
    }
}

/// Orders paths as their ASCII-lowercase forms order.
fn folded_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes()
        .map(|c| c.to_ascii_lowercase())
        .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}

/// A zigzag int field.
pub(super) fn int(object: &Object<'_>, number: u64) -> Option<i64> {
    object.get(number).and_then(Value::as_zigzag)
}

/// The `WeightedStat` list of field `list` of 0x2D2's `GemGenerationData`, field 3 of `gem`.
fn weighted_stats(gem: &Object<'_>, list: u64) -> Vec<WeightedStat> {
    let Some(generation) = gem.get(3).and_then(Value::as_object) else {
        return Vec::new();
    };
    objects(generation, list)
        .map(|entry| WeightedStat {
            stat: int(entry, 0).unwrap_or_default(),
            op: int(entry, 1).unwrap_or(1),
            weight: float(entry, 2).unwrap_or_default(),
        })
        .collect()
}

pub(super) fn float(object: &Object<'_>, number: u64) -> Option<f32> {
    object.get(number).and_then(Value::as_f32)
}

/// A string field, empty when absent.
pub(super) fn text(object: &Object<'_>, number: u64) -> String {
    object.str(number).unwrap_or_default().to_owned()
}

/// The strings of a list field.
pub(super) fn strings(object: &Object<'_>, number: u64) -> Vec<String> {
    object
        .items(number)
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// What `read` makes of each object of a list field, in a list with no room to spare: the tables
/// hold them for as long as trvd runs, most of one to three elements.
pub(super) fn read_list<T>(
    object: &Object<'_>,
    number: u64,
    read: impl Fn(&Object<'_>) -> T,
) -> Vec<T> {
    let mut list: Vec<T> = objects(object, number).map(read).collect();
    list.shrink_to_fit();
    list
}

/// The objects of a list field: each element's first section.
pub(super) fn objects<'v, 'a>(
    object: &'v Object<'a>,
    number: u64,
) -> impl Iterator<Item = &'v Object<'a>> {
    object
        .items(number)
        .unwrap_or_default()
        .iter()
        .filter_map(|value| value.as_sections().and_then(<[_]>::first))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::testing::{field, float, int, list, obj, string};
    use crate::binfab::{Element, Entity, Field, assemble_entity, encode_sections};
    use crate::varint::zigzag;

    fn body(fields: Vec<Field<'static>>) -> Vec<u8> {
        encode_sections(&[Object { fields }])
    }

    fn modifier(stat: i64, amount: f32, label: &'static str) -> Value<'static> {
        obj(vec![
            int(0, stat),
            int(1, 1),
            float(2, amount),
            string(3, label),
            field(4, Value::Fixed64(0)),
            int(5, 1),
            float(6, 0.0),
            int(7, 0),
            float(8, 0.0),
        ])
    }

    fn prefab(components: Vec<(u64, Vec<u8>)>) -> Vec<u8> {
        assemble_entity(&Entity {
            kind: 0x36,
            id: 0,
            components,
        })
    }

    /// The identity of a made-up legendary hat: 0x62 with a rarity override of -1.
    fn identity() -> Vec<u8> {
        body(vec![
            string(1, "$zq_hat_name"),
            string(2, "Equipment"),
            string(5, "$zq_hat_desc"),
            string(6, ""),
            int(8, 0),
            int(9, 4),
            int(10, 12),
            int(17, -1),
        ])
    }

    #[test]
    fn reads_an_equipment_prefab() {
        let item = item_def(
            "equipment/zq_hat",
            &prefab(vec![
                (0x00, body(vec![string(0, ""), int(2, 2)])),
                (IDENTITY_COMPONENT, identity()),
                (
                    0x4a,
                    body(vec![string(0, "zq_hat.blueprint"), float(1, 1.0 / 12.0)]),
                ),
                (
                    0x82,
                    body(vec![
                        int(0, 4),
                        field(1, list(Vec::new(), Element::Composite(2))),
                        int(3, 0),
                        int(4, -1),
                    ]),
                ),
                (
                    0x100,
                    body(vec![
                        int(1, 2),
                        int(3, 1),
                        int(7, 5),
                        field(
                            8,
                            list(
                                vec![obj(vec![int(0, 2), float(1, 0.0), int(3, 0), int(7, 1)])],
                                Element::Composite(2),
                            ),
                        ),
                        string(9, ""),
                    ]),
                ),
                (
                    0x1ba,
                    body(vec![field(
                        0,
                        obj(vec![
                            string(0, "zq_hat.blueprint"),
                            string(1, "$zq_hat_name"),
                            string(2, "$zq_hat_desc"),
                            int(3, 1),
                        ]),
                    )]),
                ),
            ]),
        )
        .expect("an item");
        assert_eq!(item.path, "equipment/zq_hat");
        assert_eq!(item.kind, 0x36);
        assert_eq!(item.components, [0x00, 0x62, 0x4a, 0x82, 0x100, 0x1ba]);
        assert!(item.has(0x100) && !item.has(0x2d2));
        assert_eq!(
            (item.name_key.as_str(), item.description_key.as_str()),
            ("$zq_hat_name", "$zq_hat_desc")
        );
        assert_eq!(item.category, "Equipment");
        assert!(!item.stackable);
        assert_eq!((item.rarity, item.item_type), (4, 12));
        assert_eq!(item.effective_rarity(), 4);
        assert_eq!(item.blueprint.as_deref(), Some("zq_hat.blueprint"));
        let equip = item.equip.as_ref().expect("0x82");
        assert_eq!(
            (equip.slot_type, equip.power_rank_key, equip.class),
            (4, 0, -1)
        );
        assert!(equip.modifiers.is_empty());
        let gear = item.gear.as_ref().expect("0x100");
        assert_eq!(
            (gear.level_requirement, gear.upgrades, gear.level),
            (2, 1, 5)
        );
        assert_eq!(gear.rolls.len(), 1);
        assert_eq!(
            (gear.rolls[0].stat, gear.rolls[0].op, gear.rolls[0].boosts),
            (2, 0, 1)
        );
        let look = item.appearance.as_ref().expect("0x1BA");
        assert_eq!(
            (look.blueprint.as_str(), look.appearance_type),
            ("zq_hat.blueprint", 1)
        );
        assert!(look.tags.is_empty());
        assert_eq!((item.ally_npc.as_ref(), item.gem.as_ref()), (None, None));
    }

    #[test]
    fn reads_allies_bonuses_and_gems() {
        let ally = item_def(
            "collections/pet/zq_bee",
            &prefab(vec![
                (IDENTITY_COMPONENT, identity()),
                (
                    0x82,
                    body(vec![
                        int(0, 11),
                        field(
                            1,
                            list(vec![modifier(9, 7.0, "zq_bee_jump")], Element::Composite(2)),
                        ),
                        int(3, 401),
                        int(4, -1),
                    ]),
                ),
                (
                    0x9a,
                    body(vec![
                        string(0, "collections/pet/zq_bee_npc"),
                        field(1, Value::Fixed64(0)),
                        int(2, 0),
                        string(3, ""),
                    ]),
                ),
            ]),
        )
        .expect("an ally");
        assert_eq!(ally.ally_npc.as_deref(), Some("collections/pet/zq_bee_npc"));
        let equip = ally.equip.as_ref().expect("0x82");
        assert_eq!((equip.slot_type, equip.power_rank_key), (11, 401));
        let jump = &equip.modifiers[0];
        assert_eq!((jump.stat, jump.op, jump.amount), (9, 1, 7.0));
        assert_eq!((jump.label.as_str(), jump.flags), ("zq_bee_jump", 1));

        let bonus = |modifiers, key, label| {
            item_def(
                "collections/mount/zq_dragon",
                &prefab(vec![
                    (IDENTITY_COMPONENT, identity()),
                    (
                        0x2e2,
                        body(vec![
                            field(0, list(modifiers, Element::Composite(2))),
                            field(1, obj(vec![int(0, key), string(1, label)])),
                        ]),
                    ),
                ]),
            )
            .and_then(|item| item.collection_bonus)
            .expect("0x2E2")
        };
        let dragon = bonus(
            vec![modifier(2, 1000.0, "zq_dragon_maxhealth")],
            500,
            "zq_pr",
        );
        assert_eq!(dragon.modifiers.len(), 1);
        assert_eq!(
            (dragon.power_rank_key, dragon.power_rank_label.as_str()),
            (500, "zq_pr")
        );
        assert!(!dragon.is_empty());
        assert!(bonus(Vec::new(), 0, "").is_empty());

        let gem = item_def(
            "item/gem/small/zq_blue_t2",
            &prefab(vec![
                (IDENTITY_COMPONENT, identity()),
                (
                    0x2d2,
                    body(vec![
                        int(0, 2),
                        field(1, list(vec![Value::Varint(zigzag(1))], Element::Scalar(0))),
                        int(2, -1),
                        field(
                            3,
                            obj(vec![
                                int(0, 1),
                                field(
                                    1,
                                    list(
                                        vec![
                                            obj(vec![int(0, 7), int(1, 1), float(2, 0.25)]),
                                            obj(vec![int(0, 2), int(1, 0), float(2, 0.5)]),
                                        ],
                                        Element::Composite(2),
                                    ),
                                ),
                                // A Fierce gem's second list: field 1's and flat health.
                                field(
                                    3,
                                    list(
                                        vec![
                                            obj(vec![int(0, 2), int(1, 1), float(2, 1.0)]),
                                            obj(vec![int(0, 7), int(1, 1), float(2, 1.0)]),
                                        ],
                                        Element::Composite(2),
                                    ),
                                ),
                            ]),
                        ),
                        int(4, 3),
                    ]),
                ),
            ]),
        )
        .and_then(|item| item.gem)
        .expect("0x2D2");
        assert_eq!(
            (gem.tier, gem.colours.as_slice(), gem.class),
            (2, &[1][..], -1)
        );
        assert_eq!(gem.level, 3);
        assert_eq!(
            gem.pool,
            [
                WeightedStat {
                    stat: 7,
                    op: 1,
                    weight: 0.25
                },
                WeightedStat {
                    stat: 2,
                    op: 0,
                    weight: 0.5
                }
            ]
        );
        let offered: Vec<(i64, i64)> = gem.offered().iter().map(|w| (w.stat, w.op)).collect();
        assert_eq!(offered, [(7, 1), (2, 0), (2, 1)]);
    }

    #[test]
    fn reads_a_conveyances_accessories() {
        // Section 1, field 3: its rider's ability. Field 4: a sail slot with no prefab, no slot
        // it stands in for and no kind, then a gun that works in flight. Field 5 is the kinds
        // it moves as, and field 6 its movement modifiers per kind.
        use crate::tables::effects::tests::strings_of;
        let sail = obj(vec![int(0, 26), string(1, "zq_ap")]);
        let gun = obj(vec![int(0, 29), string(2, "zq/Gun"), int(3, 17), int(4, 2)]);
        let f4 = field(4, list(vec![sail, gun], Element::Composite(2)));
        let kinds = [0, 2].map(|kind| Value::Varint(zigzag(kind))).to_vec();
        let f5 = field(5, list(kinds, Element::Scalar(0)));
        let mods = list(vec![modifier(8, 37.0, "zq_fast")], Element::Composite(2));
        let glide = obj(vec![int(0, 2), field(1, mods)]);
        let f6 = field(6, list(vec![glide], Element::Composite(2)));
        let fields = vec![strings_of(3, &["zq/rider"]), f4, f5, f6];
        let conveyance = encode_sections(&[Object::default(), Object { fields }]);
        let mut components = vec![(IDENTITY_COMPONENT, identity()), (0xa0, conveyance)];
        components.push((TAGS_COMPONENT, body(vec![strings_of(0, &["zqhull"])])));
        components.push((ITEM_CORE_COMPONENT, body(vec![int(2, 1), int(4, 1)])));
        let boat = item_def("collections/boat/zq", &prefab(components)).expect("an item");
        assert!(boat.delve_usable);
        assert_eq!(boat.riding_abilities, ["zq/rider"]);
        assert_eq!(boat.tags, ["zqhull"]);
        let [sail, gun] = &boat.accessories[..] else {
            panic!("{:?}", boat.accessories);
        };
        assert_eq!((sail.slot_type, sail.stands_for, sail.kind), (26, -1, -1));
        assert_eq!(
            (sail.attach_point.as_str(), sail.prefab.as_str()),
            ("zq_ap", "")
        );
        assert_eq!((gun.slot_type, gun.stands_for, gun.kind), (29, 17, 2));
        assert_eq!(gun.prefab, "zq/Gun");
        assert_eq!(boat.conveyance_kinds, [0, 2]);
        let [glide] = &boat.movement[..] else {
            panic!("{:?}", boat.movement);
        };
        let [set] = &glide.modifiers[..] else {
            panic!("{:?}", glide.modifiers);
        };
        assert_eq!(glide.kind, 2);
        assert_eq!(
            (set.stat, set.amount, set.label.as_str()),
            (8, 37.0, "zq_fast")
        );
    }

    #[test]
    fn rarity_override_wins() {
        // 0x62 with the name, the stackable flag and an override: rarity 0, no item type; an
        // empty 0x82 body reads as the class defaults.
        let item = item_def(
            "item/zq",
            &prefab(vec![
                (
                    IDENTITY_COMPONENT,
                    body(vec![string(1, "$zq"), int(8, 1), int(17, 13)]),
                ),
                (0x82, Vec::new()),
            ]),
        )
        .expect("an item");
        assert!(item.stackable);
        assert_eq!((item.rarity, item.rarity_override), (0, 13));
        assert_eq!(item.effective_rarity(), 13);
        assert_eq!(item.item_type, -1);
        let equip = item.equip.expect("an empty 0x82 is still 0x82");
        assert_eq!((equip.slot_type, equip.class), (0, -1));
        // Not an item: no identity, or not an entity at all.
        assert_eq!(item_def("x", &prefab(vec![(0x4a, body(Vec::new()))])), None);
        assert_eq!(item_def("x", b"\x1e"), None);
    }

    #[test]
    fn flagless_modifier_takes_default() {
        let read = Modifier::read(&Object {
            fields: vec![int(0, 25), int(1, 1), float(2, 30.0)],
        });
        assert_eq!(read.flags, Modifier::DEFAULT_FLAGS);
        assert_eq!((read.stat, read.amount, read.added), (25, 30.0, 0.0));
        assert!(read.label.is_empty());
    }

    #[test]
    fn lookup_ignores_case_keeps_first() {
        let item = |path: &str, rarity| ItemDef {
            rarity,
            ..ItemDef::new(path)
        };
        let catalog = ItemCatalog::from_items(vec![
            item("item/Zq_b", 1),
            item("equipment/zq_a", 2),
            item("item/zq_B", 3),
            item("item/zq_c", 4),
        ]);
        assert_eq!(catalog.len(), 3);
        assert_eq!(catalog.get("ITEM/ZQ_B").map(|i| i.rarity), Some(1));
        assert_eq!(catalog.get("equipment/zq_a").map(|i| i.rarity), Some(2));
        assert!(catalog.get("item/zq_d").is_none());
        assert_eq!(catalog.under("Item/").count(), 2);
    }
}
