//! Players built by trvd: each player's own entity made from the game's
//! data, trvd's records and trvd's rules, with no captured profile.
//!
//! The entity carries the components the official server gives an own player ([`OWN_COMPONENTS`],
//! in its order and with its section counts on the wire; OBSERVED structure of the s1b own entity).
//! Each is built with [`libretrv_entity::Body`], which takes only fields the client's class has in
//! the type it reads; a field left out keeps the client's constructor default (FACT,
//! docs/research/protocol-map/encoding.md section 3). Among what the builder sets:
//!
//! | Component | Fields | Source |
//! |---|---|---|
//! | 0x0C team | 0 to 3, f1 the players' team | [`protocol::PLAYER_TEAM`], all four fields as official players wrote them (OBSERVED); at the default 0 the own client's predicted bullets hit their own shooter (FACT `FUN_1408d9500`) |
//! | 0xA2 mount state | 0 mounted, 1 slot, 2 kind, in the others' view of a player only | [`PlayerProfile::mount`], what its client last told ([`protocol::MountState`]: a copy toggles f0 itself, FACT); the own entity keeps the client's defaults |
//! | 0x178 attachments | 2 the head's scale | the skin's field 2 (the head is drawn at 0x50 f3 × 0x178 f7 × f2, FACT `FUN_14026fb00`) |
//! | 0x194 ability bar | 0 slots: every one of the class's abilities, each at its own slot (or the item a socketed gem swaps it for, [`PlayerProfile::swaps`]), locked (0x68 field 1) until the level that unlocks it (and for a cave explorer each one at a slot type its 0x14 f7 locks whose prefab has the item core, [`PlayerBuilder::explorer_locks`]) and empty from the level whose field 0 takes it away (the Dino Tamer's stand-in passive), then, at slots no class changes (after as many as the largest class has), dodge, jump, the block tool, homeworld, reviver and friend finder, then the chosen collectables and, while it rides it, its conveyance's launcher at the slot type the conveyance gives it, then the passive of its active class's subclass at slot type 34 (the subclass class's file's subclass item), then, for a class the engine runs, the tier items of its fuel pickers, unbound ([`PlayerProfile::tiers`]), a class ability that is one of them there alone (OBSERVED 3 of 3 Tomb Raiser bars), each built by the client from its prefab with the item component's field 22 at 1, and a picker's 0x144 when the weapon has it play another than its prefab's ([`PlayerProfile::picks`]) | the class prefab's field 7 ([`libretrv_content::tables::ClassLook::abilities_at`]) |
//!
//! Every other component goes out at the client's defaults, an END per section; the head (0xDC)
//! thus takes the default head, hair and eyes (FACT, symptom.md section 2). FACT behind the
//! choices: actions need current health above zero (`FUN_1408cfd90`); the HUD shows the level from
//! 0x14 field 0 and ownership from field 4 (symptom.md section 4); maximum health and energy are
//! stats 2 and 3 computed from 0x0E (section 3); the class switch writes the skeleton into 0x50 and
//! the animation set into 0x52 (entities.md section 7); a key press uses the item in the global
//! inventory slot equipment 0x84 field 0 names at the key's slot type (400 + i ability bar slot i,
//! 700 + i class inventory slot i, 200 + i block inventory slot i), and the jump needs
//! `abilities/jump/multi` bound at slot type 40, which only the authority does (player-build.md
//! sections 1 to 3).
//!
//! Every item keeps its bar slot and its entity id while the player holds it, and a change patches
//! only the slots it fills ([`PlayerBuilder::changes`]; OBSERVED: one bar element and one binding
//! patched, s7-net-events section 8): an update that rebuilt the bar under fresh ids crashed the
//! real client (`FUN_140766850`, `FUN_140763d50`; FACT, docs/research/client-crashes.md). The rule
//! is OBSERVED on strangers' entities; that the real client takes this entity is UNKNOWN.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use libretrv_content::Install;
use libretrv_content::tables::{
    self, ClassLook, EffectMappings, ParticleMapping, Polymorph, Skin, SkinBody, SkinPart,
    slot_type,
};
use libretrv_entity::{Body, BuildError, Delta, EntityBuilder, Obj, ReadError, Val, wires};
use libretrv_store::Wallet;
use libretrv_world::combat::Sweep;
use libretrv_world::inventory::{Container, ContainerKind, Inventory, class_slot, global_slot};
pub use libretrv_world::motion::{PLAYER_BOUNDS, PLAYER_GRAVITY};
use libretrv_world::stats::StatSheet;
use libretrv_world::tower::Difficulty;
use libretrv_world::{EntityIds, ItemStack};

use super::costume::{self, Costumes};
use super::look::{self, GearLooks, Look, Part};
use super::{Collected, MasteryShown, OwnIds, PlayerProfile};
use crate::protocol;
use crate::world::classes::CLASS_NUMBERS;
use crate::world::host::geode::explorer;
use crate::world::tables::{PLACEHOLDER_BLOCKS, PLACEHOLDER_OBJECTS};

/// The components of an own player, in the official server's order, each with its section count
/// on the wire (OBSERVED, the s1b own entity; types and counts only); 0x00 is the entity's own
/// fields, two sections (FACT, the visitor `FUN_1408d19c0`).
pub const OWN_COMPONENTS: [(u64, usize); 130] = [
    (0x0, 2),
    (0x2e, 1),
    (0x10, 1),
    (0x196, 1),
    (0x192, 1),
    (0x194, 1),
    (0x1c0, 1),
    (0x120, 1),
    (0x368, 1),
    (0x374, 1),
    (0x3aa, 1),
    (0x6a, 1),
    (0x24, 1),
    (0x58, 2),
    (0x22, 1),
    (0x10c, 1),
    (0x1ea, 1),
    (0x1ec, 1),
    (0x24c, 1),
    (0x38, 1),
    (0x26, 1),
    (0x36, 1),
    (0x52, 1),
    (0x50, 1),
    (0x60, 1),
    (0x84, 1),
    (0x5e, 1),
    (0x7a, 2),
    (0x1b6, 1),
    (0x96, 1),
    (0xa6, 1),
    (0x248, 2),
    (0x14, 1),
    (0x23a, 1),
    (0x1c4, 1),
    (0xa8, 1),
    (0xda, 1),
    (0xdc, 1),
    (0xe2, 2),
    (0xf2, 1),
    (0xf4, 1),
    (0xf6, 1),
    (0xf8, 1),
    (0x390, 1),
    (0x82e, 1),
    (0x2aa, 2),
    (0x2ca, 1),
    (0x1bc, 1),
    (0x102, 1),
    (0x112, 1),
    (0x114, 1),
    (0x126, 1),
    (0x372, 1),
    (0x148, 1),
    (0x150, 1),
    (0x1ac, 1),
    (0x178, 1),
    (0x188, 1),
    (0x190, 1),
    (0xd4, 1),
    (0x1ca, 1),
    (0xa2, 1),
    (0x1cc, 1),
    (0x66, 1),
    (0x1f2, 1),
    (0x1fe, 1),
    (0x202, 1),
    (0x214, 1),
    (0x22e, 1),
    (0x250, 1),
    (0x252, 1),
    (0x258, 1),
    (0x122, 1),
    (0x27a, 1),
    (0x272, 1),
    (0x290, 1),
    (0x2a4, 1),
    (0x2b2, 1),
    (0x2b4, 1),
    (0x40, 1),
    (0x2c0, 1),
    (0x2c2, 1),
    (0x36e, 1),
    (0x360, 1),
    (0x2d4, 1),
    (0x2d8, 1),
    (0x2d6, 1),
    (0x268, 1),
    (0x2e8, 1),
    (0x2f0, 1),
    (0x308, 1),
    (0xc, 1),
    (0xe, 1),
    (0x2, 1),
    (0xa, 1),
    (0x2a, 1),
    (0x312, 1),
    (0x31e, 1),
    (0x328, 1),
    (0x33a, 1),
    (0xb8, 1),
    (0x346, 1),
    (0x348, 1),
    (0x350, 1),
    (0x354, 2),
    (0x35c, 1),
    (0x366, 1),
    (0x37c, 1),
    (0x380, 1),
    (0x38c, 1),
    (0x398, 1),
    (0x3a0, 1),
    (0x3a8, 1),
    (0x3c4, 1),
    (0x3d2, 1),
    (0x3de, 1),
    (0x7d6, 1),
    (0x7e8, 1),
    (0x7fe, 1),
    (0x802, 1),
    (0x80a, 1),
    (0x82a, 1),
    (0x82c, 1),
    (0x842, 1),
    (0x848, 1),
    (0x84e, 1),
    (0x2b8, 1),
    (0x3f2, 1),
    (0x83e, 1),
    (0x844, 1),
];

/// The entries of the per-class vectors of 0x14: the exe's class enum has 18 classes.
const CLASS_COUNT: usize = 18;
/// The stat types of 0x0E's base array (entities.md section 5).
pub const STAT_COUNT: usize = 47;
/// Stat 2, MaxHealth, and stat 3, MaxEnergy.
const MAX_HEALTH: usize = 2;
const MAX_ENERGY: usize = 3;
/// The kind byte of a player entity (OBSERVED: the own entity's).
const PLAYER_KIND: u8 = 0;

/// Field 2 of the character motion 0x22: 2 in every player entity of the goldens (OBSERVED). With
/// the client's default, 0, a fall of 20 blocks hurts a player (FACT, `FUN_1408d8790`,
/// `FUN_1408d8870`).
pub const MOTION_MODE: i64 = 2;
/// The level a newly owned class starts at.
pub const START_LEVEL: i64 = 1;
/// The ability bar's slots (FACT, its constructor `FUN_140705b40`).
pub const BAR_SLOTS: usize = 60;

/// The most launchers a ridden conveyance puts on its bar: a two-headed dragon's two cannons
/// (FACT, the install: `dragon_twoheads_*` attach `two_head_red_cannon` at slot type 35 and
/// `two_head_blue_cannon` at 29, both of kind 2; no conveyance attaches more).
pub const MOST_LAUNCHERS: usize = 2;
/// The equipment's slot types (FACT, the table at `0x141351520`).
pub const SLOT_TYPES: usize = 53;
/// The global inventory slot of ability bar slot 0 (FACT, `FUN_1408d5060`).
pub const BAR_BASE: i64 = 400;
/// Field 22 of the item component (0x62) of every item on the official bar: 1 (OBSERVED, every
/// slot of the own bar at the entity's load and in every delta of the goldens); meaning UNKNOWN.
pub const BAR_ITEM_F22: i64 = 1;
/// The item core, whose field 1 is a bar item's lock (FACT, the bar's `FUN_14033d4d0`).
const ITEM_CORE: u64 = 0x68;
/// Where the blocks a new player holds are, below `prefabs/`: the Primal set, every block of the
/// directory (seven colours in 103-457: blue, green, grey, orange, purple, red and yellow).
pub const STARTER_BLOCKS_DIR: &str = "placeable/block/primal";
/// The colours of the Primal set in 103-457 (FACT, the install), which the made-up blocks of
/// [`PlayerBuilder::synthetic`] take.
const SYNTHETIC_PRIMAL: [&str; 7] = ["blue", "green", "grey", "orange", "purple", "red", "yellow"];
/// How many of each block of [`STARTER_BLOCKS_DIR`] a new player holds.
pub const STARTER_BLOCK_COUNT: u32 = 100;
/// The slot types the class inventory holds, each at its own slot of every class
/// ([`class_slot`]): hat, face, ring, weapon, banner and food (FACT, `FUN_1406492a0`).
const CLASS_GEAR: [i64; 6] = [
    slot_type::HAT,
    slot_type::FACE,
    slot_type::RING,
    slot_type::WEAPON,
    slot_type::PVP_BANNER,
    slot_type::EDIBLE,
];
/// The slot type of a chosen block (Placeable).
pub const PLACEABLE_SLOT_TYPE: usize = 9;
/// The abilities every player has besides its class's (OBSERVED on the official bar; slot types
/// dodge 20, jump 40, block tool 10, homeworld 16, reviver 21, friend finder 25).
pub const GENERIC_ABILITIES: [&str; 6] = [
    "ability_dodge",
    "abilities/jump/multi",
    "ability_delete_block",
    "ability_homeworld",
    "ability_reviver",
    "ability_friend_finder",
];
/// The slot types of [`GENERIC_ABILITIES`], in their order (OBSERVED on the official bar), which
/// [`PlayerBuilder::synthetic`] gives them; [`PlayerBuilder::load`] reads each from its prefab.
const GENERIC_SLOT_TYPES: [usize; 6] = [20, 40, 10, 16, 21, 25];
/// The slot types whose items a class switch starts, the exe's "slots 1, 2 and 3" (INFERRED: as
/// slot types they fit the OBSERVED icicledrop, freezeblast and iceward of 3 of 3 switches).
const SWITCH_SLOT_TYPES: [i64; 3] = [
    slot_type::PRIMARY_ABILITY,
    slot_type::ABILITY1,
    slot_type::ABILITY2,
];
/// The string every made-up name of [`PlayerBuilder::synthetic`] carries (skeletons, animation
/// sets, skins, abilities, weapons, blocks), so that a test can look for it where a class body
/// must not go, such as the logs.
pub const SYNTHETIC_MARK: &str = "zqsynthetic";

/// An item the builder places: its prefab's short path and the slot type its prefab's 0x82 field 0
/// names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Equippable {
    /// The prefab's path below `prefabs/`, without the extension.
    pub path: String,
    /// The equipment slot type it binds to, when it names one of the equipment's 53.
    pub slot_type: Option<usize>,
}

/// What a picker on a player's bar plays ([`PlayerProfile::picks`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    /// The slot type it plays now.
    pub slot: i64,
    /// The one its prefab says, which a whole slot leaves unwritten.
    pub default: i64,
}

/// A player's base stats: the 47 values of 0x0E field 0. The official array is one constant for
/// every player (OBSERVED: every own entity and stranger of the goldens, 259 players, counts only)
/// that no install file holds (FACT), read from `world.base_stats` ([`BaseStats::load`]), else
/// trvd's own ([`libretrv_world::data::Data::player_base_stats`]).
#[derive(Clone, PartialEq)]
pub struct BaseStats(pub [f32; STAT_COUNT]);

impl BaseStats {
    /// trvd's own, `data`'s player base stats (type docs).
    #[must_use]
    pub fn of(data: &libretrv_world::data::Data) -> Self {
        Self(data.player_base_stats())
    }

    /// The maximum health.
    #[must_use]
    pub fn max_health(&self) -> f32 {
        self.0[MAX_HEALTH]
    }

    /// The maximum energy.
    #[must_use]
    pub fn max_energy(&self) -> f32 {
        self.0[MAX_ENERGY]
    }
}

/// The format of the base stats file `trvcap base-stats` writes.
pub const BASE_STATS_FORMAT: &str = "trv-base-stats/1";

/// Why a base stats file cannot be used ([`BaseStats::load`]). Messages hold no value.
#[derive(Debug, thiserror::Error)]
pub enum BaseStatsError {
    /// The file cannot be read.
    #[error("{0}")]
    Read(#[from] std::io::Error),
    /// A line is not JSON.
    #[error("line {0} is not JSON")]
    Json(usize),
    /// The first line names another format.
    #[error("not a {BASE_STATS_FORMAT} file")]
    Format,
    /// No `base` record holds 47 finite numbers with a maximum health above 0.
    #[error("no base array of {STAT_COUNT} finite stats with a maximum health above 0")]
    Base,
    /// The file has no `end` record.
    #[error("no end record: the file is incomplete")]
    Incomplete,
}

impl BaseStats {
    /// The base stats of a `trv-base-stats/1` file (`trvcap base-stats`): a `meta` record
    /// naming the format, a `base` record of 47 numbers, an `end` record.
    ///
    /// # Errors
    ///
    /// [`BaseStatsError`] for a file that cannot be read or is not one.
    pub fn load(path: &std::path::Path) -> Result<Self, BaseStatsError> {
        let text = std::fs::read_to_string(path)?;
        let mut base = None;
        let mut ended = false;
        for (index, line) in text.lines().enumerate() {
            let record: serde_json::Value =
                serde_json::from_str(line).map_err(|_| BaseStatsError::Json(index + 1))?;
            match record.get("type").and_then(serde_json::Value::as_str) {
                Some("meta") => {
                    let format = record.get("format").and_then(serde_json::Value::as_str);
                    if format.map(libretrv_content::current_format).as_deref()
                        != Some(BASE_STATS_FORMAT)
                    {
                        return Err(BaseStatsError::Format);
                    }
                }
                Some("base") => base = record.get("stats").and_then(base_array),
                Some("end") => ended = true,
                _ => {}
            }
            if index == 0 && record.get("type").and_then(serde_json::Value::as_str) != Some("meta")
            {
                return Err(BaseStatsError::Format);
            }
        }
        let base = base.ok_or(BaseStatsError::Base)?;
        if !ended {
            return Err(BaseStatsError::Incomplete);
        }
        Ok(base)
    }
}

/// 47 finite numbers with a maximum health above 0, as base stats.
fn base_array(stats: &serde_json::Value) -> Option<BaseStats> {
    let values = stats.as_array()?;
    if values.len() != STAT_COUNT {
        return None;
    }
    let mut base = [0.0f32; STAT_COUNT];
    for (slot, value) in base.iter_mut().zip(values) {
        let value = value.as_f64()? as f32;
        if !value.is_finite() {
            return None;
        }
        *slot = value;
    }
    (base[MAX_HEALTH] > 0.0).then_some(BaseStats(base))
}

impl fmt::Debug for BaseStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let set = self.0.iter().filter(|v| **v != 0.0).count();
        write!(f, "BaseStats({set} of {STAT_COUNT} set)")
    }
}

/// A class's body: its look, the skins it names, its abilities with the levels that unlock them
/// and its starter weapon.
#[derive(Debug, Clone)]
pub struct ClassBody {
    /// The class prefab's look.
    pub look: ClassLook,
    /// The skins its levels name, by name.
    pub skins: BTreeMap<String, Skin>,
    /// Its abilities, each with the level that unlocks it, in level order.
    pub abilities: Vec<(u64, Equippable)>,
    /// Its starter weapon, the first starter item, held at the class's weapon slot from the
    /// class's first play ([`PlayerBuilder::starter_weapon`]).
    pub weapon: Option<Equippable>,
    /// The passive it gives as another class's subclass, bound at slot type 34
    /// ([`tables::ClassGear::subclass_item`]): on the bar of a player whose active class has this
    /// class as its subclass ([`PlayerProfile::subclasses`]).
    pub subclass_item: Option<Equippable>,
}

/// Why the builder cannot load, or cannot build the others' view of a player.
#[derive(Debug, thiserror::Error)]
pub enum PlayerBuilderError {
    /// A class prefab or skin is missing or unreadable.
    #[error("{path}: {why}")]
    Content {
        /// The install path.
        path: String,
        /// What is wrong.
        why: String,
    },
    /// A body does not fit the client's class (a bug in the builder).
    #[error("building component: {0}")]
    Build(#[from] BuildError),
    /// A built body does not read back for the others' view (a bug in the builder).
    #[error("the others' view: {0}")]
    Read(#[from] ReadError),
}

/// What a `WORLD_ENTITY_UPDATE` of a player's entity carries when the player changes in place
/// ([`PlayerBuilder::changes`]): `(wire, body)` pairs, each a delta or a whole body, for its own
/// entity and for the others' view of it. Either may be empty: nothing of it changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// For the player's own client.
    pub own: Vec<(u64, Vec<u8>)>,
    /// For the other players' clients: without what only the owner gets.
    pub others: Vec<(u64, Vec<u8>)>,
}

impl Changes {
    /// `body` of component `wire` for the own entity and the others' view alike.
    fn both(&mut self, wire: u64, body: Vec<u8>) {
        self.own.push((wire, body.clone()));
        self.others.push((wire, body));
    }
}

/// [`PlayerBuilderError::Content`] of the install path `path`, for an error reading it.
fn unreadable<E: fmt::Display>(path: &str) -> impl FnOnce(E) -> PlayerBuilderError + '_ {
    move |error| PlayerBuilderError::Content {
        path: path.to_owned(),
        why: error.to_string(),
    }
}

/// Builds players' own entities (module docs).
#[derive(Debug, Clone)]
pub struct PlayerBuilder {
    classes: BTreeMap<i64, ClassBody>,
    generic: Vec<Equippable>,
    blocks: Vec<Equippable>,
    stats: BaseStats,
    /// Per kind of [`COLLECTION_KINDS`], in its order: every collectable of the kind, by key.
    collections: Vec<Vec<Equippable>>,
    /// Per kind of [`OWNED_KINDS`], in its order: every collectable's key.
    owned_only: Vec<Vec<String>>,
    /// What the game gives every player ([`PlayerBuilder::with_unlocks`]): each kind's keys, as
    /// the builder spells them.
    defaults: BTreeMap<i64, BTreeSet<String>>,
    /// trvd's stand-ins for what the tutorial gives, with what they bring, the defaults left out
    /// ([`PlayerBuilder::is_stand_in`]).
    stand_ins: BTreeSet<(i64, String)>,
    /// What owning a collectable brings ([`PlayerBuilder::with_unlocks`]), by kind and key.
    children: BTreeMap<(i64, String), Vec<(i64, String)>>,
    /// The look of gear on the model, and the styles (`super::look`).
    looks: GearLooks,
    /// The costumes and secondary skins (`super::costume`).
    costumes: Costumes,
    /// What the class abilities' attacks do to blocks, by prefab path
    /// ([`tables::BlockAttacks`]).
    attacks: tables::BlockAttacks,
    /// The swings of each melee ability whose shape hangs on a bone and whose swing the
    /// install's animations give ([`tables::Swings`]), by prefab path.
    swings: BTreeMap<String, SwingSet>,
    /// The players' scale, 0x2E field 4: the world content's, which its throws are worked out at
    /// ([`PlayerBuilder::with_world`]).
    scale: f32,
    /// The ids of the recipes every player knows, as the registry spells them
    /// ([`tables::RecipeBook::defaults`]).
    recipes: Vec<String>,
    /// The world content's item catalog, which the containers' item bodies read
    /// ([`PlayerBuilder::with_world`]).
    items: Arc<tables::ItemCatalog>,
    /// The fuel pickers' tier items ([`PlayerBuilder::with_tiers`]).
    tiers: Tiers,
    /// The charges 0x174 of the items whose use consumes them, the flasks, by key
    /// ([`PlayerBuilder::with_charges`]).
    charged: BTreeMap<String, tables::ItemCharges>,
}

/// The tier items of the fuel pickers ([`PlayerBuilder::with_tiers`]).
#[derive(Debug, Clone, Default)]
struct Tiers {
    /// Each fuel picker's tier items, unbound, by its key.
    items: BTreeMap<String, Vec<Equippable>>,
    /// The most any class's bar holds at once, an id role each.
    most: usize,
}

/// The swings of one melee ability ([`PlayerBuilder::swing_set`]): its variants, in
/// [`tables::Swings::get`]'s order, and the order the client plays them in.
#[derive(Debug, Clone, PartialEq)]
pub struct SwingSet {
    /// Its variants.
    pub variants: Vec<VariantSwing>,
    /// The order of the variants; `None` for one variant.
    pub cycle: Option<tables::SwingCycle>,
}

/// One variant of a [`SwingSet`], its times in seconds of its animation at speed 1.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantSwing {
    /// Its animation's length.
    pub duration: f32,
    /// Whether the client plays it at the attack speed, else at speed 1
    /// (`tables::SwingPath::at_attack_speed`).
    pub at_attack_speed: bool,
    /// When a held attack's next swing begins: its `interruptible` event, else its end
    /// (OBSERVED, rig 2: the knight's swings began 0.243 and 0.283 s apart at attack speed 179,
    /// which is `interruptible` less the hit, then the next one's hit, over 1.79).
    pub next_at: f32,
    /// Its hits, in time order: each hit window's end with that window's sweep, each single
    /// `hit` with its pose's ([`Sweep::of_window`], [`Sweep::of_hit`]).
    pub hits: Vec<(f32, Option<Arc<Sweep>>)>,
    /// All its hits' sweeps together, for a strike not timed by the animation ([`Sweep::of`]).
    pub sweep: Option<Arc<Sweep>>,
    /// Its animation's text events, in time order: seconds, text.
    pub events: Vec<(f32, String)>,
}

impl VariantSwing {
    /// The variant of `path`, each of its sweeps holding the same moments of `second`, the swing
    /// at its ability's second bone (`tables::Swings::second`): both passes one sweep, a target
    /// struck once per hit across them (FACT for a creature's, `FUN_14076e360`; INFERRED for a
    /// player's, one code path in the exe).
    #[must_use]
    pub fn of(path: &tables::SwingPath, second: Option<&tables::SwingPath>) -> Self {
        let passes: Vec<&tables::SwingPath> = std::iter::once(path).chain(second).collect();
        let both = |sweep: &dyn Fn(&tables::SwingPath) -> Option<Sweep>| {
            let anchors = passes.iter().filter_map(|pass| sweep(pass));
            Sweep::new(anchors.flat_map(|sweep| sweep.anchors().to_vec())).map(Arc::new)
        };
        let mut hits: Vec<(f32, Option<Arc<Sweep>>)> = path
            .hit_windows()
            .into_iter()
            .map(|(begin, end)| (end, both(&|pass| Sweep::of_window(pass, begin, end))))
            .chain(
                path.hits()
                    .map(|time| (time, both(&|pass| Sweep::of_hit(pass, time)))),
            )
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let next_at = path
            .events
            .iter()
            .find(|(_, event)| event == "interruptible")
            .map_or(path.duration, |(time, _)| *time);
        Self {
            duration: path.duration,
            at_attack_speed: path.at_attack_speed,
            next_at,
            hits,
            sweep: both(&|pass| Sweep::of(std::slice::from_ref(pass))),
            events: path.events.clone(),
        }
    }
}

impl SwingSet {
    /// The variant a new swing plays, after the variant `last` begun `elapsed` seconds of its
    /// animation ago (`tables::SwingCycle::after`).
    #[must_use]
    pub fn next(&self, last: Option<usize>, elapsed: f32) -> usize {
        let duration = last
            .and_then(|last| self.variants.get(last))
            .map_or(0.0, |variant| variant.duration);
        self.cycle
            .as_ref()
            .map_or(0, |cycle| cycle.after(last, elapsed, duration))
            .min(self.variants.len().saturating_sub(1))
    }

    /// The variant after `variant` in a held attack.
    #[must_use]
    pub fn after(&self, variant: usize) -> usize {
        self.cycle
            .as_ref()
            .and_then(|cycle| cycle.next.get(variant).copied())
            .unwrap_or(0)
            .min(self.variants.len().saturating_sub(1))
    }
}

/// The swings of each ability of `swings`, by its path, folded.
fn swing_sets(swings: &tables::Swings) -> BTreeMap<String, SwingSet> {
    swings
        .abilities()
        .map(|(ability, paths)| {
            let set = SwingSet {
                variants: (paths.iter())
                    .map(|path| {
                        let seconds = swings.second(ability);
                        let second = seconds.iter().find(|second| second.variant == path.variant);
                        VariantSwing::of(path, second)
                    })
                    .collect(),
                cycle: swings.cycle(ability).cloned(),
            };
            (ability.to_ascii_lowercase(), set)
        })
        .collect()
}

/// A collection kind whose collectables go on the bar (0x1BC): its `KCollectionType`, its field
/// in 0x1BC, the equipment slot type the chosen one binds to, and where the collectables are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CollectionKind {
    /// The `KCollectionType`, as `Equip`'s first parameter names it (OBSERVED: 2 mount, 5
    /// magrider, 7 wings, docs/research/s7-net-events.md section 8; FACT the exe's enum for the
    /// rest, `libretrv_content::tables::collection_type`).
    pub kind: i64,
    /// Its object in 0x1BC: the type itself below 6, one more from 6 on (OBSERVED: mounts f2,
    /// magriders f5, flasks f7, wings f8 in S1's own entity; FACT `FUN_14064ee90` for the rest,
    /// docs/research/gear-items.md section 6.1).
    pub field: u64,
    /// The slot type its chosen collectable binds on the bar (OBSERVED: S1's strangers bound 7,
    /// 8, 11, 12, 13, 14, 22, 26, 27, 30 and 31 into the bar).
    pub slot_type: usize,
    /// What stands on the bar when none is chosen: 0, the kind's default when the player owns
    /// it, else the first it owns in path order; none ([`NONE_BY_DEFAULT`]) for the emblems and
    /// allies.
    pub pick: usize,
    /// Their directory below `prefabs/`; a key is the prefab's path below `prefabs/`.
    pub dir: &'static str,
    /// The slot type their 0x82 names (FACT, the install: 1,200 mounts at 12, 73 magriders at
    /// 22, 97 wings at 13, 23 flasks at 7 and 26 emblems at 30 in `collections/flask`, 75 tomes
    /// at 8, 70 boats at 14, 94 sails at 26, 24 fishing poles at 27).
    pub prefab_slot_type: usize,
}

impl CollectionKind {
    const fn new(kind: i64, field: u64, slot_type: usize, dir: &'static str) -> Self {
        Self {
            kind,
            field,
            slot_type,
            pick: 0,
            dir,
            prefab_slot_type: slot_type,
        }
    }
}

/// The [`CollectionKind::pick`] of a kind with nothing on the bar until the player chooses.
pub const NONE_BY_DEFAULT: usize = usize::MAX;

/// The allies' `KCollectionType`, `Pet` (FACT, the exe's enum).
pub const ALLY_KIND: i64 = 3;

/// The collection kinds trvd puts on the bar, in the order of their bar slots, each player's
/// chosen one of those it owns ([`PlayerBuilder::owns`]) bound on its bar
/// (OBSERVED: slot types 12, 22 and 13 bound to bar slots 13, 15 and 17 in the hub capture's own
/// entity). The emblems' two entries are the flask's two slots, [`EMBLEM_SLOT_TYPES`]: they are
/// chosen not by 0x1BC's `Equip`, which the client refuses for their kind (FACT,
/// `FUN_14064e1e0`), but by 0x22E's, into [`PlayerProfile::emblems`].
pub const COLLECTION_KINDS: [CollectionKind; 11] = [
    CollectionKind::new(2, 2, 12, "collections/mount"),
    CollectionKind::new(5, 5, 22, "collections/magrider"),
    CollectionKind::new(7, 8, 13, "collections/wings"),
    CollectionKind::new(6, 7, 7, "collections/flask"),
    CollectionKind::new(8, 9, 8, "collections/tome"),
    CollectionKind::new(9, 10, 14, "collections/boat"),
    CollectionKind::new(10, 11, 26, "collections/sail"),
    CollectionKind::new(11, 12, 27, "collections/fishing"),
    // The flask's two emblem slots, empty until the player puts one in.
    CollectionKind {
        pick: NONE_BY_DEFAULT,
        ..CollectionKind::new(EMBLEM_KIND, 14, 30, "collections/flask")
    },
    CollectionKind {
        pick: NONE_BY_DEFAULT,
        // Every emblem's 0x82 names slot type 30 (FACT); slot 31's item says 31 in an override.
        prefab_slot_type: 30,
        ..CollectionKind::new(EMBLEM_KIND, 14, 31, "collections/flask")
    },
    // An ally stands on the bar (slot type 11) only once chosen: it follows its player
    // (`libretrv_world::allies`).
    CollectionKind {
        pick: NONE_BY_DEFAULT,
        ..CollectionKind::new(ALLY_KIND, 3, 11, "collections/pet")
    },
];

/// The emblems' `KCollectionType`, `FlaskEffect` (FACT, the exe's enum), which 0x1BC's `Equip`
/// cannot choose (FACT, `FUN_14064e1e0` refuses kinds 1 and 13): 0x22E's `Equip` puts them in the
/// flask ([`EMBLEM_SLOT_TYPES`]).
pub const EMBLEM_KIND: i64 = 13;

/// The slot types of the flask's two emblem slots, 0x22E's index 0 and 1 (FACT `FUN_1406d9c70`:
/// the emblem's item is built with 0x82 f0 30 or 31), each of [`PlayerProfile::emblems`].
pub const EMBLEM_SLOT_TYPES: [usize; 2] = [30, 31];

/// 0x22E `FlaskUserComponent`, the flask's emblems per class (FACT `FUN_1406da3b0`; its index,
/// 279, is the field 4 of its `Equip` and `Unequip`).
pub const FLASK_USER: u64 = 0x22e;

/// The collection kinds trvd fills with nothing on the bar: their `KCollectionType`, 0x1BC
/// field and source (FACT, gear-items.md section 6.1): fish, keyed by their item paths
/// (`collections/collection_fish`; a fish joins at the Loot Collector), badges and auras, every
/// prefab of their directory; the geode companions and the mementos, every key of their
/// collection table (a `.binfab` source, [`tables::collection_groups`]): the companions' item
/// paths, the mementos' unlockers' (FACT, `collection_geodecompanion`, `collection_memento`).
pub const OWNED_KINDS: [(i64, u64, &str); 5] = [
    (12, 13, "item/fish"),
    (14, 15, "collections/badge"),
    (15, 16, "collections/aura"),
    (16, 21, "collections/collection_geodecompanion.binfab"),
    (18, 23, "collections/collection_memento.binfab"),
];

/// 0x1BC's field of the kind object of `KCollectionType` `kind`: the kind below 6, one more up to
/// the auras' 16, then 21 to 23 for kinds 16 to 18 (FACT, `FUN_14064ee90`; gear-items.md section
/// 6.1).
#[must_use]
pub const fn collection_field(kind: i64) -> Option<u64> {
    match kind {
        0..=5 => Some(kind as u64),
        6..=15 => Some(kind as u64 + 1),
        16..=18 => Some(kind as u64 + 5),
        _ => None,
    }
}

/// A kind object's f2: each favourite's position to `{0: key}` (FACT, the element's visitor
/// `FUN_1407cd5d0`).
#[must_use]
pub fn favorites_map(keys: &BTreeMap<u64, String>) -> Val {
    let entries = keys.iter().map(|(at, key)| {
        let element = Obj::new().with(0, Val::Str(key.clone()));
        (*at, Val::Obj(element))
    });
    Val::Map(entries.collect())
}

/// 0x1BC's f19 or f20 of `recent`: each entry's number to `{0: kind, 1: key}` (OBSERVED, the
/// `Collectable` entries of aw and na held those two fields alone).
fn recent_map(recent: &super::Recent) -> Val {
    let entries = recent.entries().map(|(at, kind, key)| {
        let element = Obj::new()
            .with(0, Val::Int(kind))
            .with(1, Val::Str(key.to_owned()));
        (at, Val::Obj(element))
    });
    Val::Map(entries.collect())
}

/// How many classes 0x1BC's per-class selections hold (OBSERVED: 18 entries in every kind).
const SELECTION_SLOTS: usize = 18;

/// The mount every new player owns, "Slow Sebastian": ours, for the Golden Thread tutorial trvd
/// does not run, whose claim `golden_thread_adventureworld_craft_shoes` gives it (FACT).
pub const DEFAULT_MOUNT: &str = "collections/mount/horse_starter";

/// The magrider every new player owns, "Rickety Minecart": ours, for the tutorial's cart station
/// trvd does not run, whose recipe `recipe_magrider_starter` makes it (FACT).
pub const DEFAULT_MAGRIDER: &str = "collections/magrider/starter";

/// The fishing pole every player owns, data/fishing.yaml's `starter_pole` (103-457: the Basic
/// Fishing Pole): ours, until Saltwater Sam's store, which sells it, is served. It pays no mastery,
/// as the mount's does not, and a player who owns poles but never chose one sees it on the bar's
/// slot 27 where the first it owned stood (cosmetic).
#[must_use]
pub fn default_pole() -> &'static str {
    &libretrv_world::data::Data::builtin().fishing().starter_pole
}

impl PlayerBuilder {
    /// The builder for the classes of [`CLASS_NUMBERS`], read from `install`, with `stats`; what
    /// the abilities' attacks do comes from the world content ([`PlayerBuilder::with_attacks`]).
    ///
    /// # Errors
    ///
    /// [`PlayerBuilderError::Content`] when a class prefab or one of its skins is missing or does
    /// not read.
    pub fn load(install: &Install, stats: BaseStats) -> Result<Self, PlayerBuilderError> {
        let equippable = |path: &str| {
            let path = path.strip_suffix(".prefab").unwrap_or(path);
            let file = format!("prefabs/{path}.binfab");
            let data = install.read(&file).map_err(unreadable(&file))?;
            Ok::<_, PlayerBuilderError>(Equippable {
                path: path.to_owned(),
                slot_type: slot_type(&data),
            })
        };
        let read = |path: String| {
            install
                .read(&path)
                .map_err(unreadable(&path))
                .map(|data| (path, data))
        };
        let mut classes = BTreeMap::new();
        for (number, stem) in CLASS_NUMBERS {
            let (path, data) = read(format!("{}/{stem}.binfab", tables::CLASS_DIR))?;
            let look = tables::class_look(&data).ok_or_else(|| PlayerBuilderError::Content {
                path,
                why: "no skeleton or animation set".into(),
            })?;
            let mut skins = BTreeMap::new();
            for name in look.skins.values() {
                let (path, data) = read(format!("{}/{name}.binfab", tables::SKIN_DIR))?;
                let skin = tables::skin(&data).ok_or_else(|| PlayerBuilderError::Content {
                    path,
                    why: "no skeleton".into(),
                })?;
                skins.insert(name.clone(), skin);
            }
            let abilities = look
                .abilities
                .iter()
                .flat_map(|(level, paths)| paths.iter().map(move |path| (*level, path)))
                .map(|(level, path)| equippable(path).map(|item| (level, item)))
                .collect::<Result<Vec<_>, _>>()?;
            let weapon = look
                .starter_items
                .first()
                .map(|path| equippable(path))
                .transpose()?;
            let subclass_item = tables::class_gear(&data).and_then(|gear| gear.subclass_item);
            let subclass_item = subclass_item.map(|path| equippable(&path)).transpose()?;
            classes.insert(
                number,
                ClassBody {
                    look,
                    skins,
                    abilities,
                    weapon,
                    subclass_item,
                },
            );
        }
        let generic = GENERIC_ABILITIES
            .iter()
            .map(|path| equippable(path))
            .collect::<Result<Vec<_>, _>>()?;
        let blocks = starter_blocks(install)
            .iter()
            .map(|path| equippable(path))
            .collect::<Result<Vec<_>, _>>()?;
        let collections = COLLECTION_KINDS
            .iter()
            .map(|kind| collectables(install, kind))
            .collect();
        let owned_only = OWNED_KINDS
            .iter()
            .map(|(_, _, source)| owned_keys(install, source))
            .collect();
        let looks = GearLooks::load(install, &CLASS_NUMBERS).map_err(unreadable("prefabs"))?;
        let costumes =
            Costumes::load(install, &CLASS_NUMBERS).map_err(unreadable(tables::SKIN_DIR))?;
        let swings = tables::Swings::load(install).map_err(unreadable("models"))?;
        for (ability, why) in &swings.skipped {
            tracing::debug!(
                ability,
                why,
                "a melee ability's swing not read; it sweeps S1's arc"
            );
        }
        let swings = swing_sets(&swings);
        let unlocks = tables::Unlocks::load(install).unwrap_or_else(|error| {
            tracing::warn!(%error, "the default collectables did not read; a new player owns none");
            tables::Unlocks::default()
        });
        let builder = Self {
            classes,
            generic,
            blocks,
            stats,
            collections,
            owned_only,
            defaults: BTreeMap::new(),
            stand_ins: BTreeSet::new(),
            children: BTreeMap::new(),
            looks,
            costumes,
            attacks: tables::BlockAttacks::default(),
            swings,
            scale: libretrv_world::data::Data::builtin().player_scale(),
            recipes: Vec::new(),
            items: Arc::default(),
            tiers: Tiers::default(),
            charged: BTreeMap::new(),
        };
        Ok(builder.with_unlocks(&unlocks))
    }

    /// A builder of these classes (wire number to body), generic abilities and stats, for tests.
    #[must_use]
    pub fn from_parts(
        classes: BTreeMap<i64, ClassBody>,
        generic: Vec<Equippable>,
        blocks: Vec<Equippable>,
        stats: BaseStats,
    ) -> Self {
        Self {
            classes,
            generic,
            blocks,
            stats,
            collections: vec![Vec::new(); COLLECTION_KINDS.len()],
            owned_only: vec![Vec::new(); OWNED_KINDS.len()],
            defaults: BTreeMap::new(),
            stand_ins: BTreeSet::new(),
            children: BTreeMap::new(),
            looks: GearLooks::default(),
            costumes: Costumes::default(),
            attacks: tables::BlockAttacks::default(),
            swings: BTreeMap::new(),
            scale: libretrv_world::data::Data::builtin().player_scale(),
            recipes: Vec::new(),
            items: Arc::default(),
            tiers: Tiers::default(),
            charged: BTreeMap::new(),
        }
    }

    /// This builder with `item` among every class's abilities, unlocked at `level`, for tests.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_class_ability(mut self, level: u64, item: Equippable) -> Self {
        for body in self.classes.values_mut() {
            body.abilities.push((level, item.clone()));
        }
        self
    }

    /// This builder with `stats` as its players' base stats.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_stats(mut self, stats: BaseStats) -> Self {
        self.stats = stats;
        self
    }

    /// This builder with `attacks` as what the abilities' attacks do (the world content's,
    /// `libretrv_world::WorldContent::attacks`).
    #[must_use]
    pub fn with_attacks(mut self, attacks: tables::BlockAttacks) -> Self {
        self.attacks = attacks;
        self
    }

    /// This builder with the world content's attacks ([`PlayerBuilder::with_attacks`]), player
    /// scale, so that a player is drawn at the scale its throws are worked out at, the recipes
    /// every player knows ([`PlayerBuilder::with_recipes`]) and the item catalog
    /// ([`PlayerBuilder::with_items`]), its fuel pickers' tiers ([`PlayerBuilder::with_tiers`])
    /// and its flasks' charges ([`PlayerBuilder::with_charges`]).
    #[must_use]
    pub fn with_world(self, content: &libretrv_world::WorldContent) -> Self {
        Self {
            scale: content.data.player_scale(),
            ..self
                .with_attacks(content.attacks.clone())
                .with_recipes(content.recipes.defaults())
                .with_items(Arc::clone(&content.items))
                .with_tiers(&content.abilities)
                .with_charges(&content.abilities)
        }
    }

    /// This builder with the charges 0x174 of the items of `abilities` whose use consumes them
    /// (`libretrv_world::flask`): a bar slot of one holds the count its holder's pool and stats show
    /// ([`PlayerProfile::fuel`], [`PlayerProfile::stats`]; OBSERVED, every own entry and 183 of
    /// 183 strangers).
    #[must_use]
    pub fn with_charges(mut self, abilities: &tables::AbilityUses) -> Self {
        let charged = abilities.iter().filter(|item| item.consumes_charges());
        self.charged = charged
            .filter_map(|item| Some((item.path.clone(), item.charges.clone()?)))
            .collect();
        self
    }

    /// Whether a pool of `kinds` feeds an item whose use consumes charges
    /// ([`PlayerBuilder::with_charges`]).
    #[must_use]
    pub fn feeds_charges(&self, kinds: &[u32]) -> bool {
        let fuel = |charges: &tables::ItemCharges| u32::try_from(charges.fuel).ok();
        (self.charged.values()).any(|charges| fuel(charges).is_some_and(|f| kinds.contains(&f)))
    }

    /// The count `item` shows on `profile`'s bar, its 0x174 f0, when its use consumes charges
    /// and `profile` holds its pool ([`PlayerBuilder::with_charges`]).
    fn charges_of(&self, item: &Equippable, profile: &PlayerProfile) -> Option<i64> {
        let charges = self.charged.get(&tables::prefab_key(&item.path))?;
        let fuel = u32::try_from(charges.fuel).ok()?;
        let pool = profile.fuel.iter().find(|entry| entry.kind == fuel)?;
        let capacity = libretrv_world::flask::capacity(charges, profile.stats.as_ref());
        Some(libretrv_world::flask::shown(pool.amount?, capacity))
    }

    /// This builder with the tier items of the engine-ready fuel pickers on `abilities`' class
    /// lists, each unbound in 0x84, as the authority adds them (FACT `FUN_1406dd0b0`), and an id
    /// role for each a class's bar may hold at once, its pickers' most per slot type, appended
    /// after every other role so that no id moves.
    #[must_use]
    pub fn with_tiers(mut self, abilities: &tables::AbilityUses) -> Self {
        let mut most = 0;
        for class in abilities.classes() {
            let mut by_slot: BTreeMap<Option<i64>, usize> = BTreeMap::new();
            let ready = abilities
                .class_abilities(class)
                .filter(|p| abilities.engine_ready(p));
            for ability in ready.filter_map(|p| abilities.get(p)) {
                let tables::UseKind::FuelPick(pick) = &ability.kind else {
                    continue;
                };
                let tiers = pick.tiers.iter().map(|(_, item)| Equippable {
                    path: item.clone(),
                    slot_type: None,
                });
                self.tiers
                    .items
                    .insert(ability.path.clone(), tiers.collect());
                let held = by_slot.entry(ability.slot_type).or_default();
                *held = (*held).max(pick.tiers.len());
            }
            most = most.max(by_slot.values().sum());
        }
        self.tiers.most = most;
        self
    }

    /// This builder with `items` as the item catalog the containers' item bodies read.
    #[must_use]
    pub fn with_items(mut self, items: Arc<tables::ItemCatalog>) -> Self {
        self.items = items;
        self
    }

    /// What the class abilities' attacks do to blocks, by prefab path.
    #[must_use]
    pub fn attacks(&self) -> &tables::BlockAttacks {
        &self.attacks
    }

    /// This builder with `defaults` as the ids of the recipes every player knows (the world
    /// content's, [`tables::RecipeBook::defaults`]), which 0x1BC lists before a player's own.
    #[must_use]
    pub fn with_recipes(mut self, defaults: &[String]) -> Self {
        self.recipes = defaults.to_vec();
        self
    }

    /// This builder with the swings too of what swaps put on the listed classes' bars
    /// (`ENGINE_CLASSES`, `world/actions.rs`), `abilities`' class lists beyond the class
    /// prefabs' own, read from `install`: the knight's horse shot then hits 0.17 s into its
    /// animation, not at the 0.3 s of an unread one. An unlisted class's swapped melee keeps the
    /// fixed delay.
    #[must_use]
    pub fn with_swapped_swings(
        mut self,
        install: &Install,
        abilities: &tables::AbilityUses,
    ) -> Self {
        let bar: BTreeSet<&str> = abilities.bar().collect();
        let mut more = tables::Swings::default();
        for class in crate::world::actions::ENGINE_CLASSES {
            let swapped = abilities.class_abilities(class);
            more = more.with_more(install, class, swapped.filter(|path| !bar.contains(path)));
        }
        for (ability, why) in &more.skipped {
            tracing::debug!(ability, why, "a swapped melee ability's swing not read");
        }
        self.swings.extend(swing_sets(&more));
        self
    }

    /// This builder with `swings` as its melee abilities' swings, for tests.
    #[must_use]
    pub fn with_swings(mut self, swings: &tables::Swings) -> Self {
        self.swings = swing_sets(swings);
        self
    }

    /// The swings of the melee ability at `path` (as `BeginOrQueueInteraction` names it): those
    /// of the prefab its melee volume is ([`tables::BlockAttacks::melee_source`]), with that
    /// prefab's path, if its swing was read.
    #[must_use]
    pub fn swing_set(&self, path: &str) -> Option<(String, &SwingSet)> {
        let source = self.attacks.melee_source(path);
        let set = self.swings.get(&source)?;
        Some((source, set))
    }

    /// This builder with `costumes` as its costumes and secondary skins, for tests.
    #[must_use]
    pub fn with_costumes(mut self, costumes: Costumes) -> Self {
        self.costumes = costumes;
        self
    }

    /// The costumes and secondary skins it builds with.
    #[must_use]
    pub fn costumes(&self) -> &Costumes {
        &self.costumes
    }

    /// This builder with `looks` as the look of gear and the styles, for tests.
    #[must_use]
    pub fn with_looks(mut self, looks: GearLooks) -> Self {
        self.looks = looks;
        self
    }

    /// The look of gear and the styles it builds with.
    #[must_use]
    pub fn looks(&self) -> &GearLooks {
        &self.looks
    }

    /// This builder with `collections`, per kind of [`COLLECTION_KINDS`] in its order, for tests.
    #[must_use]
    pub fn with_collections(mut self, collections: Vec<Vec<Equippable>>) -> Self {
        self.collections = collections;
        self.collections.resize(COLLECTION_KINDS.len(), Vec::new());
        self
    }

    /// The builder with `keys` the collectables of the kind of [`OWNED_KINDS`] `kind`, for tests.
    #[must_use]
    pub fn with_owned_only(mut self, kind: i64, keys: Vec<String>) -> Self {
        if let Some(index) = OWNED_KINDS.iter().position(|(k, _, _)| *k == kind) {
            self.owned_only[index] = keys;
        }
        self
    }

    /// A builder without an install, for tests: every class of [`CLASS_NUMBERS`] with a made-up
    /// body named after its stem, the generic abilities at the official bar's slot types, a
    /// made-up block of each Primal colour ([`STARTER_BLOCKS_DIR`]), the placeholder content's
    /// blocks and object items ([`crate::world::tables`]) and trvd's base stats. Every made-up
    /// name carries [`SYNTHETIC_MARK`]. Its players keep the client's rules in every class
    /// ([`libretrv_entity::rules::check_own_player`]).
    #[must_use]
    pub fn synthetic() -> Self {
        let classes = CLASS_NUMBERS
            .iter()
            .map(|(number, stem)| (*number, synthetic_class(stem)))
            .collect();
        let generic = GENERIC_ABILITIES
            .iter()
            .zip(GENERIC_SLOT_TYPES)
            .map(|(path, slot_type)| Equippable {
                path: (*path).to_owned(),
                slot_type: Some(slot_type),
            })
            .collect();
        let placeholder = PLACEHOLDER_BLOCKS
            .iter()
            .chain(PLACEHOLDER_OBJECTS.iter().map(|(item, _)| item))
            .map(|path| (*path).to_owned());
        let blocks = SYNTHETIC_PRIMAL
            .iter()
            .map(|colour| format!("placeable/block/{SYNTHETIC_MARK}/primal_{colour}"))
            .chain(placeholder)
            .map(|path| Equippable {
                path,
                slot_type: Some(PLACEABLE_SLOT_TYPE),
            })
            .collect();
        let collections = COLLECTION_KINDS
            .iter()
            .map(|kind| {
                (1..=2)
                    .map(|n| Equippable {
                        // The emblems share the flasks' directory.
                        path: if kind.kind == EMBLEM_KIND {
                            format!("{}/{SYNTHETIC_MARK}_effect_{n}", kind.dir)
                        } else {
                            format!("{}/{SYNTHETIC_MARK}_{n}", kind.dir)
                        },
                        slot_type: Some(kind.slot_type),
                    })
                    .collect()
            })
            .collect();
        let base = BaseStats::of(libretrv_world::data::Data::builtin());
        let made_up = |kind: i64, key: String| tables::Collectable { kind, key };
        let first = |dir: &str| format!("{dir}/{SYNTHETIC_MARK}_1");
        let knight = made_up(
            tables::collection_type::SKIN,
            format!("{SYNTHETIC_MARK}_knight_costume"),
        );
        let blade = made_up(
            tables::collection_type::EQUIPMENT_APPEARANCE,
            format!("{SYNTHETIC_MARK}_blade.blueprint"),
        );
        let unlocks = tables::Unlocks {
            defaults: vec![
                made_up(2, first("collections/mount")),
                made_up(5, first("collections/magrider")),
                made_up(6, first("collections/flask")),
            ],
            children: vec![(knight, vec![blade])],
        };
        Self::from_parts(classes, generic, blocks, base)
            .with_collections(collections)
            .with_looks(synthetic_looks())
            .with_costumes(synthetic_costumes())
            .with_unlocks(&unlocks)
    }

    /// This builder with what `unlocks` gives (`libretrv_content::tables::Unlocks`): its defaults
    /// what every player owns and [`DEFAULT_MOUNT`], [`DEFAULT_MAGRIDER`] and [`default_pole`]
    /// what every player owns but one that begins in the tutorial
    /// ([`PlayerBuilder::is_stand_in`]), each with what it brings, and its rules what owning a
    /// collectable brings. A collectable the builder lacks is left out, logged once (103-457: the
    /// misspelt `crimefigter_lvl1`).
    #[must_use]
    pub fn with_unlocks(mut self, unlocks: &tables::Unlocks) -> Self {
        let resolve = |builder: &Self, found: &tables::Collectable| {
            let key = builder.collectable_key(found.kind, &found.key);
            let key = key.map(|key| (found.kind, key.to_owned()));
            if key.is_none() {
                tracing::warn!(
                    kind = found.kind,
                    key = %found.key,
                    "a collectable of the unlocks table the builder lacks; left out"
                );
            }
            key
        };
        let pole = default_pole();
        let ours = [(2, DEFAULT_MOUNT), (5, DEFAULT_MAGRIDER), (11, pole)].map(|(kind, key)| {
            tables::Collectable {
                kind,
                key: key.to_owned(),
            }
        });
        let defaults: Vec<(i64, String)> = (unlocks.defaults.iter())
            .filter_map(|found| resolve(&self, found))
            .collect();
        let stand_ins: Vec<(i64, String)> = (ours.iter())
            .filter_map(|found| resolve(&self, found))
            .collect();
        let children = (unlocks.children.iter())
            .filter_map(|(trigger, given)| {
                let given = given.iter().filter_map(|found| resolve(&self, found));
                Some((resolve(&self, trigger)?, given.collect()))
            })
            .collect();
        self.children = children;
        self.defaults = BTreeMap::new();
        for (kind, key) in self.with_children(defaults) {
            self.defaults.entry(kind).or_default().insert(key);
        }
        let stand_ins = self.with_children(stand_ins).into_iter();
        self.stand_ins = stand_ins
            .filter(|(kind, key)| !self.is_default(*kind, key))
            .collect();
        self
    }

    /// `given` with what each of it brings ([`PlayerBuilder::with_unlocks`]), each once, in
    /// order.
    fn with_children(&self, given: Vec<(i64, String)>) -> Vec<(i64, String)> {
        let mut seen = BTreeSet::new();
        let mut all: Vec<(i64, String)> = given
            .into_iter()
            .filter(|g| seen.insert(g.clone()))
            .collect();
        let mut at = 0;
        while let Some(next) = all.get(at) {
            let brought = self.children.get(next).into_iter().flatten();
            let brought: Vec<_> = brought
                .filter(|child| seen.insert((*child).clone()))
                .cloned()
                .collect();
            all.extend(brought);
            at += 1;
        }
        all
    }

    /// What `given` (each `(KCollectionType, key)`) gives a player to keep: each collectable
    /// the builder has, as it spells it, with what it brings, each once, the defaults left out
    /// (every player owns them already); a stand-in stays, which a player that begins in the
    /// tutorial lacks.
    #[must_use]
    pub fn collectables_given<'a>(
        &self,
        given: impl IntoIterator<Item = (i64, &'a str)>,
    ) -> Vec<(i64, String)> {
        let spelled = given
            .into_iter()
            .filter_map(|(kind, key)| Some((kind, self.collectable_key(kind, key)?.to_owned())));
        let all = self.with_children(spelled.collect());
        all.into_iter()
            .filter(|(kind, key)| !self.is_default(*kind, key))
            .collect()
    }

    /// Whether every player owns the collectable of kind `kind` keyed `key` (the defaults,
    /// [`PlayerBuilder::with_unlocks`]).
    #[must_use]
    pub fn is_default(&self, kind: i64, key: &str) -> bool {
        self.defaults
            .get(&kind)
            .is_some_and(|keys| keys.contains(key))
    }

    /// Whether the collectable of kind `kind` keyed `key` is one of trvd's stand-ins for what the
    /// tutorial gives, which every player owns but an account that begins in the tutorial
    /// ([`super::Collected::no_stand_ins`]): [`DEFAULT_MOUNT`], [`DEFAULT_MAGRIDER`],
    /// [`default_pole`] and what they bring.
    #[must_use]
    pub fn is_stand_in(&self, kind: i64, key: &str) -> bool {
        self.stand_ins.contains(&(kind, key.to_owned()))
    }

    /// Whether `profile`'s player owns the collectable of kind `kind` keyed `key`, as the builder
    /// spells it: the one ownership test. A collectable is owned when the game gives it every
    /// player ([`PlayerBuilder::with_unlocks`]), when it is a level skin of an owned class at or
    /// below the class's level (FACT, the class switch unlocks it, `FUN_140644650`), when the
    /// account earned it ([`super::Collected`]), or when the account's all-collections switch is
    /// on and covers it: every collectable but the recipes and the badges play earns, which stay
    /// earned under it.
    #[must_use]
    pub fn owns(&self, profile: &PlayerProfile, kind: i64, key: &str) -> bool {
        self.owns_of(&profile.collected, kind, key) || self.class_skin_of(profile, kind, key)
    }

    /// [`PlayerBuilder::owns`] without the all-collections switch: what the player has of its
    /// own, against which a grant is new.
    #[must_use]
    pub fn earned(&self, profile: &PlayerProfile, kind: i64, key: &str) -> bool {
        self.earned_of(&profile.collected, kind, key) || self.class_skin_of(profile, kind, key)
    }

    /// [`PlayerBuilder::owns`] for the account that holds `collected`, its class level skins
    /// aside: for a test of a collectable no class gives.
    #[must_use]
    pub fn owns_of(&self, collected: &Collected, kind: i64, key: &str) -> bool {
        self.earned_of(collected, kind, key) || (collected.all && self.switched(kind, key))
    }

    /// [`PlayerBuilder::earned`] for the account that holds `collected`, its class level skins
    /// aside.
    #[must_use]
    pub fn earned_of(&self, collected: &Collected, kind: i64, key: &str) -> bool {
        let stand_in = !collected.no_stand_ins && self.is_stand_in(kind, key);
        self.is_default(kind, key) || stand_in || collected.holds(kind, key)
    }

    /// Whether `key` is a skin of kind `kind` that `profile`'s classes give
    /// ([`PlayerBuilder::class_skin`]).
    fn class_skin_of(&self, profile: &PlayerProfile, kind: i64, key: &str) -> bool {
        kind == tables::collection_type::SKIN && self.class_skin(profile, key)
    }

    /// Whether the all-collections switch owns the collectable of kind `kind` keyed `key`
    /// ([`PlayerBuilder::owns`]).
    fn switched(&self, kind: i64, key: &str) -> bool {
        use tables::collection_type::{BADGE, RECIPE};
        kind != RECIPE && !(kind == BADGE && self.earnable_badge(key))
    }

    /// Whether the badge `key` is one play earns: one the item catalog gives a group and rank
    /// (`libretrv_content::tables::ItemDef::badge`).
    #[must_use]
    pub fn earnable_badge(&self, key: &str) -> bool {
        self.items.get(key).is_some_and(|item| item.badge.is_some())
    }

    /// Whether the skin `name` is a level skin `profile`'s player owns: one of an owned class's
    /// at or below the class's level there ([`ClassLook::skin_at`], the skin it wears without a
    /// costume, among them).
    fn class_skin(&self, profile: &PlayerProfile, name: &str) -> bool {
        profile.owned_classes.iter().any(|class| {
            let Some(body) = self.classes.get(class) else {
                return false;
            };
            let level = u64::from(profile.progress_of(*class).level);
            let skins = &body.look.skins;
            skins.range(..=level).any(|(_, skin)| skin == name)
                || body.look.skin_at(level) == Some(name)
        })
    }

    /// The level skins of class `class` (a wire number) named at the levels above `from` up to
    /// `to`: the class look's table of level skins, which [`PlayerBuilder::owns`] reads.
    pub fn level_skins(&self, class: i64, from: u32, to: u32) -> impl Iterator<Item = &str> {
        let skins = self.classes.get(&class).map(|body| &body.look.skins);
        let levels = u64::from(from) + 1..=u64::from(to);
        let reached = skins
            .into_iter()
            .flat_map(move |skins| skins.range(levels.clone()));
        reached.map(|(_, skin)| skin.as_str())
    }

    /// `profile` as its player is shown: without the styles, costumes, secondary skins and ally
    /// looks it no longer owns ([`PlayerBuilder::owns`]), which its store keeps, so that the
    /// switch or a grant brings them back; and with `ridden`, the collectables it rides (each kind
    /// and key: the conveyance, the wings through a glide), held on its bar and owned while it
    /// rides them, whatever its ownership says, since a ride ends only on the client
    /// (docs/research/client-crashes.md).
    #[must_use]
    pub fn owned_view(
        &self,
        mut profile: PlayerProfile,
        ridden: &[(i64, String)],
    ) -> PlayerProfile {
        use tables::collection_type::{EQUIPMENT_APPEARANCE, SECONDARY_SKIN, SKIN};
        for (kind, key) in ridden {
            profile.collected.insert(*kind, key.clone());
            profile.selected.insert(*kind, key.clone());
        }
        let mut styles = std::mem::take(&mut profile.styles);
        let mut costumes = std::mem::take(&mut profile.costumes);
        let mut secondary = std::mem::take(&mut profile.secondary);
        let owns = |kind, key: &str| self.owns(&profile, kind, key);
        for by_type in styles.values_mut() {
            by_type.retain(|_, name| owns(EQUIPMENT_APPEARANCE, name));
        }
        styles.retain(|_, by_type| !by_type.is_empty());
        costumes.retain(|_, name| owns(SKIN, name));
        for skins in secondary.values_mut() {
            skins.retain(|name| owns(SECONDARY_SKIN, name));
        }
        secondary.retain(|_, skins| !skins.is_empty());
        let mut ally_looks = std::mem::take(&mut profile.ally_looks);
        for look in ally_looks.values_mut() {
            let owns = |kind, key: &mut String| {
                if !key.is_empty() && !self.owns(&profile, kind, key) {
                    key.clear();
                }
            };
            owns(tables::collection_type::PET, &mut look.pet);
            owns(
                tables::collection_type::GEODE_COMPANION,
                &mut look.companion,
            );
        }
        ally_looks.retain(|_, look| *look != super::AllyLook::default());
        profile
            .with_styles(styles)
            .with_costumes(costumes, secondary)
            .with_ally_looks(ally_looks)
    }

    /// Every collectable of [`COLLECTION_KINDS`] and [`OWNED_KINDS`] `profile`'s player owns
    /// ([`PlayerBuilder::owns`]), by its prefab path, kind after kind, each once: what its
    /// collection bonuses come from.
    pub fn owned<'a>(&'a self, profile: &'a PlayerProfile) -> impl Iterator<Item = &'a str> {
        let bar = COLLECTION_KINDS.iter().zip(&self.collections);
        let bar = bar.flat_map(|(kind, items)| items.iter().map(|item| (kind.kind, &item.path)));
        let owned = OWNED_KINDS.iter().zip(&self.owned_only);
        let owned = owned.flat_map(|((kind, _, _), keys)| keys.iter().map(|key| (*kind, key)));
        let mut seen = BTreeSet::new();
        bar.chain(owned)
            .filter(|(kind, key)| self.owns(profile, *kind, key))
            .map(|(_, key)| key.as_str())
            .filter(move |key| seen.insert(*key))
    }

    /// Every collectable of the `KCollectionType` `kind` a built player may own, by key: those of
    /// [`COLLECTION_KINDS`] and [`OWNED_KINDS`], the styles, the costumes and the secondary skins;
    /// empty for a kind trvd does not fill.
    pub fn collectables_of(&self, kind: i64) -> Vec<&str> {
        use tables::collection_type::{EQUIPMENT_APPEARANCE, SECONDARY_SKIN, SKIN};
        match kind {
            EQUIPMENT_APPEARANCE => return self.looks.styles().map(look::Style::name).collect(),
            SKIN => return self.costumes.skin_names().collect(),
            SECONDARY_SKIN => return self.costumes.secondary_names().collect(),
            _ => {}
        }
        let bar = COLLECTION_KINDS
            .iter()
            .position(|k| k.kind == kind)
            .and_then(|index| self.collections.get(index))
            .into_iter()
            .flatten()
            .map(|item| item.path.as_str());
        let owned = OWNED_KINDS
            .iter()
            .position(|(k, _, _)| *k == kind)
            .and_then(|index| self.owned_only.get(index))
            .into_iter()
            .flatten()
            .map(String::as_str);
        bar.chain(owned).collect()
    }

    /// The key under which a built player owns the collectable of the `KCollectionType` `kind`
    /// keyed `key` (ASCII case ignored): a style (also by its short name,
    /// [`GearLooks::style_named`]), a costume, a secondary skin, or one of [`COLLECTION_KINDS`] and
    /// [`OWNED_KINDS`]; `None` for any other.
    #[must_use]
    pub fn collectable_key(&self, kind: i64, key: &str) -> Option<&str> {
        use tables::collection_type::{EQUIPMENT_APPEARANCE, SECONDARY_SKIN, SKIN};
        let named = |name: &&str| name.eq_ignore_ascii_case(key);
        match kind {
            EQUIPMENT_APPEARANCE => self.looks.style_named(key).map(look::Style::name),
            SKIN => self.costumes.skin_names().find(named),
            SECONDARY_SKIN => self.costumes.secondary_names().find(named),
            _ => self.collectables_of(kind).into_iter().find(named),
        }
    }

    /// The `KCollectionType` of the collectable keyed `key`, when a built player may own it: one
    /// of [`COLLECTION_KINDS`] and [`OWNED_KINDS`] by its prefab path, else a costume, a secondary
    /// skin or a style by its name ([`PlayerBuilder::collectable_key`]), a costume's name before a
    /// style's short name.
    #[must_use]
    pub fn kind_of(&self, key: &str) -> Option<i64> {
        use tables::collection_type::{EQUIPMENT_APPEARANCE, SECONDARY_SKIN, SKIN};
        COLLECTION_KINDS
            .iter()
            .zip(&self.collections)
            .find(|(_, items)| items.iter().any(|item| item.path == key))
            .map(|(kind, _)| kind.kind)
            .or_else(|| {
                OWNED_KINDS
                    .iter()
                    .zip(&self.owned_only)
                    .find(|(_, keys)| keys.iter().any(|k| k == key))
                    .map(|((kind, _, _), _)| *kind)
            })
            .or_else(|| {
                [SKIN, SECONDARY_SKIN, EQUIPMENT_APPEARANCE]
                    .into_iter()
                    .find(|kind| self.collectable_key(*kind, key).is_some())
            })
    }

    /// The collectable of kind `kind` (a `KCollectionType`) keyed `key` that goes on the bar, when
    /// a built player may own it ([`COLLECTION_KINDS`]).
    #[must_use]
    pub fn collectable(&self, kind: i64, key: &str) -> Option<&Equippable> {
        let index = COLLECTION_KINDS.iter().position(|k| k.kind == kind)?;
        self.collections[index].iter().find(|item| item.path == key)
    }

    /// Whether the collections window lists `key` under kind `kind`, as 0x1BC's kind object
    /// lists what may be owned: a style, a costume or secondary skin, a bar collectable, or one
    /// of [`OWNED_KINDS`].
    #[must_use]
    pub fn lists(&self, kind: i64, key: &str) -> bool {
        use tables::collection_type::{EQUIPMENT_APPEARANCE, SECONDARY_SKIN, SKIN};
        let owned_only = OWNED_KINDS.iter().zip(&self.owned_only);
        match kind {
            EQUIPMENT_APPEARANCE => self.looks.styles().any(|style| style.name() == key),
            SKIN => self.costumes.skin_names().any(|name| name == key),
            SECONDARY_SKIN => self.costumes.secondary_names().any(|name| name == key),
            _ => {
                self.collectable(kind, key).is_some()
                    || owned_only
                        .filter(|((owned, _, _), _)| *owned == kind)
                        .any(|(_, keys)| keys.iter().any(|held| held == key))
            }
        }
    }

    /// The collectable `profile` has on the bar for the kind at `index` of [`COLLECTION_KINDS`]:
    /// the one it chose when it owns it, none when its choice is empty (it took it off, or an
    /// admin took the chosen one away), else the kind's [`CollectionKind::pick`]: its default
    /// when it owns that, else the first it owns. Without a profile it owns the defaults alone.
    /// An emblem slot's choice is its [`PlayerProfile::emblems`] entry: the one pair, filtered
    /// by ownership here, that the bar, the power rank and 0x22E show alike.
    fn selected(&self, profile: Option<&PlayerProfile>, index: usize) -> Option<&Equippable> {
        let items = self.collections.get(index)?;
        let kind = COLLECTION_KINDS.get(index)?;
        let given = |item: &Equippable| {
            self.is_default(kind.kind, &item.path) || self.is_stand_in(kind.kind, &item.path)
        };
        let owns = |item: &&Equippable| match profile {
            Some(profile) => self.owns(profile, kind.kind, &item.path),
            None => given(item),
        };
        let chosen = profile.and_then(|p| match emblem_slot(kind) {
            Some(slot) => p.emblems.get(slot),
            None => p.selected.get(&kind.kind),
        });
        let fallback = || {
            if kind.pick == NONE_BY_DEFAULT {
                return None;
            }
            let default = items.iter().find(|item| given(item) && owns(item));
            default.or_else(|| items.iter().find(|item| owns(item)))
        };
        match chosen {
            Some(key) if key.is_empty() => None,
            Some(key) => items
                .iter()
                .filter(owns)
                .find(|item| &item.path == key)
                .or_else(fallback),
            None => fallback(),
        }
    }

    /// The collectables a player holds on its bar, one place per kind of [`COLLECTION_KINDS`]
    /// the builder holds any of, in order: `profile`'s choices, the kinds' fallbacks without one
    /// ([`PlayerBuilder::selected`]), none where it has none; then its first launcher
    /// ([`PlayerProfile::launchers`]), then its subclass's passive ([`PlayerBuilder::subclass_item`]),
    /// then its other launchers, a two-headed dragon's second head (after the passive, so that every
    /// slot laid before keeps its place). Each keeps the same bar slot and binding whatever stands
    /// there.
    fn chosen<'a>(&'a self, profile: Option<&'a PlayerProfile>) -> Vec<Option<&'a Equippable>> {
        let launcher = |k: usize| profile.and_then(|profile| profile.launchers.get(k));
        (0..COLLECTION_KINDS.len())
            .filter(|index| !self.collections[*index].is_empty())
            .map(|index| self.selected(profile, index))
            .chain([launcher(0)])
            .chain([profile.and_then(|profile| self.subclass_item(profile))])
            .chain((1..MOST_LAUNCHERS).map(launcher))
            .collect()
    }

    /// The passive of `profile`'s subclass, the subclass of its active class
    /// ([`ClassBody::subclass_item`]); none without one.
    #[must_use]
    pub fn subclass_item(&self, profile: &PlayerProfile) -> Option<&Equippable> {
        let subclass = profile.subclasses.get(&profile.active_class)?;
        self.classes.get(subclass)?.subclass_item.as_ref()
    }

    /// The emblems `profile` has in the flask's two slots ([`EMBLEM_SLOT_TYPES`]), "" for none:
    /// those of [`PlayerProfile::emblems`] it owns.
    #[must_use]
    pub fn emblems(&self, profile: &PlayerProfile) -> [String; 2] {
        EMBLEM_SLOT_TYPES.map(|slot_type| {
            let index = COLLECTION_KINDS
                .iter()
                .position(|k| k.slot_type == slot_type);
            let item = index.and_then(|index| self.selected(Some(profile), index));
            item.map(|item| item.path.clone()).unwrap_or_default()
        })
    }

    /// 0x22E of `profile`: its [`PlayerBuilder::emblems`] in each of the 18 classes' entries,
    /// always two strings (FACT `FUN_1406d9630` makes the array of 2), since trvd's players
    /// choose their collectables for every class at once (docs/research/client-crashes.md
    /// section 6).
    fn flask_user(&self, profile: &PlayerProfile) -> Result<Body, BuildError> {
        let pair: Vec<Val> = self.emblems(profile).into_iter().map(Val::Str).collect();
        let class = Val::Obj(Obj::new().with(0, Val::List(pair)));
        let mut body = Body::new(FLASK_USER)?;
        body.set(0, Val::List(vec![class; SELECTION_SLOTS]))?;
        Ok(body)
    }

    /// The collectables `profile` has on its bar with the slot type each binds, for their stats
    /// (`libretrv_world::stats::chosen_modifiers`).
    #[must_use]
    pub fn chosen_on_bar(&self, profile: &PlayerProfile) -> Vec<(&str, usize)> {
        (0..COLLECTION_KINDS.len())
            .filter_map(|index| {
                let item = self.selected(Some(profile), index)?;
                Some((item.path.as_str(), COLLECTION_KINDS[index].slot_type))
            })
            .collect()
    }

    /// The collections component's body (0x1BC) of the player of `profile`: per kind of
    /// [`COLLECTION_KINDS`], every collectable it owns (field 0, [`PlayerBuilder::owns`]) and the
    /// chosen one for each of the 18 classes (field 1), the styles, costumes, secondary skins,
    /// badges and auras it owns, the recipes it knows (kind 1), the other kinds at the client's
    /// defaults.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the body does not fit the client's class, a bug here.
    pub fn collections_body(&self, profile: &PlayerProfile) -> Result<Vec<u8>, BuildError> {
        Ok(self
            .collections(profile, self.knows_recipes(profile))?
            .encode())
    }

    /// Whether the player of `profile` knows any recipe: field 1 of its 0x1BC is written then.
    fn knows_recipes(&self, profile: &PlayerProfile) -> bool {
        !self.recipes.is_empty() || !profile.recipes.is_empty()
    }

    /// 0x1BC of `profile`; with `recipes`, the recipes it knows in field 1 (kind 1): the defaults,
    /// then those it unlocked, none chosen.
    fn collections(&self, profile: &PlayerProfile, recipes: bool) -> Result<Body, BuildError> {
        let mut body = Body::new(0x1bc)?;
        if recipes {
            let known = self
                .recipes
                .iter()
                .chain(&profile.recipes)
                .map(|id| Val::Str(id.clone()))
                .collect();
            body.set(
                1,
                Val::Obj(
                    Obj::new()
                        .with(0, Val::List(known))
                        .with(1, Val::List(vec![Val::Str(String::new()); SELECTION_SLOTS])),
                ),
            )?;
        }
        use tables::collection_type::{EQUIPMENT_APPEARANCE, SECONDARY_SKIN, SKIN};
        let owned = |kind: i64, names: &mut dyn Iterator<Item = &str>| -> Vec<Val> {
            names
                .filter(|name| self.owns(profile, kind, name))
                .map(|name| Val::Str(name.to_owned()))
                .collect()
        };
        // The styles, kind 0 at field 0, none chosen there, since a style is put on at its class
        // and item type in 0x1B6 (OBSERVED: the official own entities' field 1 held 18 empty
        // names).
        let styles = owned(
            EQUIPMENT_APPEARANCE,
            &mut self.looks.styles().map(look::Style::name),
        );
        // The costumes, kind 4 at field 4, and the secondary skins, kind 17 at field 22, none
        // chosen there: 0x1AC holds them per class (OBSERVED: the official own entities' field 1
        // held 18 empty names in both).
        let costumes = owned(SKIN, &mut self.costumes.skin_names());
        let secondary = owned(SECONDARY_SKIN, &mut self.costumes.secondary_names());
        // A kind the builder holds none of stays at the client's defaults.
        let filled = [
            self.looks.styles().next().is_some(),
            self.costumes.skin_names().next().is_some(),
            self.costumes.secondary_names().next().is_some(),
        ];
        for ((field, owned), filled) in [(0, styles), (4, costumes), (22, secondary)]
            .into_iter()
            .zip(filled)
        {
            if !filled {
                continue;
            }
            body.set(
                field,
                Val::Obj(
                    Obj::new()
                        .with(0, Val::List(owned))
                        .with(1, Val::List(vec![Val::Str(String::new()); SELECTION_SLOTS])),
                ),
            )?;
        }
        for ((kind, field, _), keys) in OWNED_KINDS.iter().zip(&self.owned_only) {
            let owned: Vec<Val> = keys
                .iter()
                .filter(|key| self.owns(profile, *kind, key))
                .map(|key| Val::Str(key.clone()))
                .collect();
            if keys.is_empty() {
                continue;
            }
            body.set(
                *field,
                Val::Obj(
                    Obj::new()
                        .with(0, Val::List(owned))
                        .with(1, Val::List(vec![Val::Str(String::new()); SELECTION_SLOTS])),
                ),
            )?;
        }
        let mut written = BTreeSet::new();
        for (index, kind) in COLLECTION_KINDS.iter().enumerate() {
            let items = &self.collections[index];
            if items.is_empty() || !written.insert(kind.field) {
                continue;
            }
            let owned = items
                .iter()
                .filter(|item| self.owns(profile, kind.kind, &item.path))
                .map(|item| Val::Str(item.path.clone()))
                .collect();
            // The emblems' choice lives in 0x22E, f14.f1 empty (OBSERVED, every own entry).
            let chosen = (self.selected(Some(profile), index))
                .filter(|_| kind.kind != EMBLEM_KIND)
                .map(|item| item.path.clone())
                .unwrap_or_default();
            let selections = vec![Val::Str(chosen); SELECTION_SLOTS];
            body.set(
                kind.field,
                Val::Obj(
                    Obj::new()
                        .with(0, Val::List(owned))
                        .with(1, Val::List(selections)),
                ),
            )?;
        }
        // The favourites, in their kind's object (an object of f2 alone for a kind the builder
        // fills with nothing).
        for (kind, keys) in profile.favorites.kinds() {
            let Some(field) = collection_field(kind) else {
                continue;
            };
            let mut object = match body.get(0, field) {
                Some(Val::Obj(object)) => object.clone(),
                _ => Obj::new(),
            };
            object.put(0, 2, favorites_map(keys));
            body.set(field, Val::Obj(object))?;
        }
        // Recently Equipped and Recently Acquired, when they list any.
        for (field, recent) in [
            (19, &profile.recent.equipped),
            (20, &profile.recent.acquired),
        ] {
            if recent.entries().next().is_some() {
                body.set(field, recent_map(recent))?;
            }
        }
        Ok(body)
    }

    /// The wire numbers of the classes it builds, in order.
    pub fn classes(&self) -> impl Iterator<Item = i64> + '_ {
        self.classes.keys().copied()
    }

    /// What a new player holds (libretrv-world's `PlayerSeed::starter_items`): the starter class's
    /// starter weapon ([`PlayerBuilder::starter_weapon`]; every class's without one, as in
    /// trvd's tests, where every class is available) and the blocks in the build bag,
    /// [`STARTER_BLOCK_COUNT`] of each block of [`STARTER_BLOCKS_DIR`], in path order. Another
    /// class's weapon comes when the class is granted (`libretrv_world::Registry::grant_class`).
    #[must_use]
    pub fn starter_items(&self, starter: Option<i64>) -> Vec<(ContainerKind, usize, ItemStack)> {
        let classes: Vec<i64> = match starter {
            Some(class) => vec![class],
            None => self.classes().collect(),
        };
        let weapons = classes
            .into_iter()
            .filter_map(|class| self.starter_weapon(class));
        let blocks = self.blocks.iter().enumerate().map(|(at, block)| {
            (
                ContainerKind::Build,
                at,
                ItemStack::new(block.path.clone(), STARTER_BLOCK_COUNT),
            )
        });
        weapons.chain(blocks).collect()
    }

    /// The starter weapon of `class` (a wire number) at its class inventory slot,
    /// `class × 6 + 3` (FACT, `FUN_1406492a0`; OBSERVED in the strangers of S1,
    /// docs/research/gear-inventory.md section 2.4): the class prefab's first starter item, which
    /// the game's `SetClass` grants on the class's first play (components.md 0x14, FACT
    /// `FUN_1406469c0`). `None` for a class the builder lacks or one without a weapon.
    #[must_use]
    pub fn starter_weapon(&self, class: i64) -> Option<(ContainerKind, usize, ItemStack)> {
        let weapon = self.classes.get(&class)?.weapon.as_ref()?;
        let at = class_slot(
            usize::try_from(class).ok()?,
            i64::try_from(weapon.slot_type?).ok()?,
        )?;
        let stack = ItemStack::new(weapon.path.clone(), 1);
        Some((ContainerKind::Class, at, stack))
    }

    /// The standard inventory holding [`PlayerBuilder::starter_items`] of every class under ids
    /// from `ids`: what a new player holds where every class is available, for tests.
    #[must_use]
    pub fn starter_inventory(&self, ids: &EntityIds) -> Inventory {
        let mut inventory = Inventory::new();
        for (kind, at, stack) in self.starter_items(None) {
            // Every starter's slot lies in the standard layout and starts empty.
            let _ = inventory.put_new(kind, at, &stack, ids);
        }
        inventory
    }

    /// The equipment component's body of the player of `profile`, whose chosen block is at global
    /// slot `placeable` (none for `None`): the host checks that the slot holds one.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the body does not fit the client's class, a bug here.
    pub fn equipment_body(
        &self,
        profile: &PlayerProfile,
        placeable: Option<i64>,
    ) -> Result<Vec<u8>, BuildError> {
        let ids = OwnIds {
            entity: 0,
            embedded: Vec::new(),
        };
        let layout = self.layout(
            profile.active_class,
            profile.level(),
            self.chosen(Some(profile)),
            &profile.swaps,
            profile.tiers,
            &ids,
        );
        let face_hide = self.look(profile).as_ref().map_or(0, Look::face_hide);
        Ok(equipment(&layout, profile, placeable, face_hide)?.encode())
    }

    /// Where a player of class `class` at `level` holds its bar's items, each with the id of its
    /// role from `ids` ([`PlayerBuilder::max_embedded`]): the class's abilities at their own slots,
    /// locked until the level unlocks them (OBSERVED: the level-1 trial held all eleven, six
    /// locked), a `swaps` item in an ability's place with its role and lock (FACT `FUN_1407a0390`),
    /// none from the level that takes it away ([`ClassLook::removed_at`]); then, at slots no class
    /// changes, the generic abilities and the `chosen` collectables ([`PlayerBuilder::chosen`]);
    /// then with `tiers` each unlocked fuel picker's tier items at the last roles
    /// ([`PlayerBuilder::with_tiers`]), a class item that is one of them laid once, as the tier.
    /// An item keeps its slot and id while held, across class switches and level ups too (OBSERVED,
    /// every switch of the goldens).
    fn layout<'a>(
        &'a self,
        class: i64,
        level: u64,
        chosen: Vec<Option<&'a Equippable>>,
        swaps: &'a BTreeMap<String, Equippable>,
        tiers: bool,
        ids: &OwnIds,
    ) -> Layout<'a> {
        let body = self.classes.get(&class);
        let abilities = body.map(|c| c.abilities.as_slice()).unwrap_or_default();
        let generic_at = self.ability_roles();
        let chosen_at = generic_at + self.generic.len();
        let locked: BTreeSet<usize> = abilities
            .iter()
            .enumerate()
            .filter(|(_, (unlocked, _))| *unlocked > level)
            .map(|(i, _)| i)
            .collect();
        // An item a level up to `level` takes away leaves its slot empty; every other keeps its
        // slot and id.
        let kept = |item: &Equippable| {
            let removed = body.and_then(|c| c.look.removed_at(&item.path));
            removed.is_none_or(|at| at > level)
        };
        let class_abilities = abilities
            .iter()
            .enumerate()
            .filter(|(_, (_, item))| kept(item));
        let class_abilities = class_abilities.map(|(i, (_, item))| {
            let swapped = swaps.get(&tables::prefab_key(&item.path));
            (i, swapped.unwrap_or(item), id_at(ids, i))
        });
        let generic = self
            .generic
            .iter()
            .enumerate()
            .map(|(g, item)| (generic_at + g, item, id_at(ids, self.ability_roles() + g)));
        let tier_at = chosen_at + chosen.len();
        let chosen = chosen.into_iter().enumerate().filter_map(|(k, item)| {
            let role = self.ability_roles() + self.generic.len() + k;
            Some((chosen_at + k, item?, id_at(ids, role)))
        });
        let mut bar: Vec<_> = class_abilities.chain(generic).chain(chosen).collect();
        let picks = bar
            .iter()
            .filter(|(slot, ..)| tiers && !locked.contains(slot));
        let held = picks.filter_map(|(_, item, _)| {
            let key = tables::prefab_key(&item.path);
            self.tiers.items.get(&key)
        });
        let held: Vec<&Equippable> = held.flatten().take(self.tiers.most).collect();
        // A class item that is one of them is laid once, as the tier (OBSERVED, 3 of 3 bars).
        let tier_keys: BTreeSet<String> =
            held.iter().map(|i| tables::prefab_key(&i.path)).collect();
        bar.retain(|(slot, item, _)| {
            *slot >= generic_at || !tier_keys.contains(&tables::prefab_key(&item.path))
        });
        let tier_role = self.max_embedded() - self.tiers.most;
        for (k, item) in held.into_iter().enumerate() {
            bar.push((tier_at + k, item, id_at(ids, tier_role + k)));
        }
        bar.retain(|(slot, _, _)| *slot < BAR_SLOTS);
        Layout { bar, locked }
    }

    /// The id roles ([`PlayerBuilder::max_embedded`]) whose item differs between the player of
    /// `before` and of `after`, or is locked in one and not in the other: after a class switch,
    /// those of the class abilities the classes do not share at the same slot; after a level up,
    /// those of the abilities it unlocks; after a gem's swap, those it swaps. Each needs a fresh
    /// id, since the client takes it as a new item; every other role keeps its id, and the client
    /// its entity (the generic abilities and the collectables, which trvd's players choose for
    /// every class at once).
    #[must_use]
    pub fn renewed_roles(&self, before: &PlayerProfile, after: &PlayerProfile) -> Vec<usize> {
        // With each role's index as its id, the layout gives every item's role.
        let roles = OwnIds {
            entity: 0,
            embedded: (0..self.max_embedded() as u64).collect(),
        };
        let held = |profile: &PlayerProfile| -> BTreeMap<i64, (String, bool)> {
            let layout = self.layout(
                profile.active_class,
                profile.level(),
                self.chosen(Some(profile)),
                &profile.swaps,
                profile.tiers,
                &roles,
            );
            layout
                .bar
                .iter()
                .map(|(slot, item, role)| {
                    (*role, (item.path.clone(), layout.locked.contains(slot)))
                })
                .collect()
        };
        let (was, now) = (held(before), held(after));
        (0..self.max_embedded())
            .filter(|role| {
                let role = *role as i64;
                was.get(&role) != now.get(&role)
            })
            .collect()
    }

    /// `layout` of `profile`'s player with, for a cave explorer, the bar's items at the slot types
    /// its 0x14 f7 locks ([`libretrv_world::geode::explorer::OwnParts::locked_slots`], FACT
    /// `FUN_140670a60`) locked too, each whose prefab has the item core that holds the lock (FACT:
    /// every ability item but a passive has it, [`tables::ITEM_COMPONENTS`]). OBSERVED entry.md
    /// §7.6, the Shadow Hunter's cave bar: slots 0, 1, 9, 10 and 15 (types 17, 1, 2, 3 and the
    /// flask's 7) locked, its passive, subclass, pet, flask effects and tome not, nor the mounts.
    fn explorer_locks(&self, profile: &PlayerProfile, layout: &mut Layout<'_>) {
        let Some(parts) = &profile.explorer else {
            return;
        };
        let Layout { bar, locked } = layout;
        for (slot, item, _) in bar.iter() {
            let slot_type = item.slot_type.and_then(|t| i64::try_from(t).ok());
            let shut = slot_type.is_some_and(|t| parts.locked_slots.contains(&t));
            let core = self
                .items
                .get(&item.path)
                .is_some_and(|def| def.has(ITEM_CORE));
            if shut && core {
                locked.insert(*slot);
            }
        }
    }

    /// The id roles of the class abilities: as many as the largest class has, the first of each
    /// class's abilities taking the first.
    fn ability_roles(&self) -> usize {
        self.classes
            .values()
            .map(|c| c.abilities.len())
            .max()
            .unwrap_or(0)
    }

    /// The kinds of [`COLLECTION_KINDS`] the builder holds collectables of, each a bar slot and an
    /// id role.
    fn collection_roles(&self) -> usize {
        self.collections
            .iter()
            .filter(|items| !items.is_empty())
            .count()
    }

    /// The id role of the collectable bound at slot type `slot_type`, one entry of
    /// [`COLLECTION_KINDS`] (an emblem kind has two): the index into [`OwnIds::embedded`] of the
    /// id the one there has; `None` for an entry the builder holds none of. A newly chosen
    /// collectable takes a fresh id there, the one id that changes.
    #[must_use]
    pub fn collectable_role(&self, slot_type: usize) -> Option<usize> {
        let index = COLLECTION_KINDS
            .iter()
            .position(|k| k.slot_type == slot_type)?;
        if self.collections.get(index)?.is_empty() {
            return None;
        }
        let rank = self.collections[..index]
            .iter()
            .filter(|items| !items.is_empty())
            .count();
        Some(self.ability_roles() + self.generic.len() + rank)
    }

    /// The most entities a built player's bar embeds, one per role (`PlayerBuilder::layout`): as
    /// many abilities as the largest class has, the generic abilities, one collectable per kind,
    /// a ridden conveyance's launchers, the subclass's passive and the most tier items a bar holds.
    /// The items it holds have libretrv-world's ids.
    #[must_use]
    pub fn max_embedded(&self) -> usize {
        let (launcher, subclass) = (MOST_LAUNCHERS, 1);
        self.ability_roles()
            + self.generic.len()
            + self.collection_roles()
            + launcher
            + subclass
            + self.tiers.most
    }

    /// The ability bar of a player of class `class` whose own entity got `ids`, in slot order,
    /// without gem swaps ([`PlayerBuilder::usable_bar_at`] has them): each ability's prefab path
    /// below `prefabs/` and the entity id its own entity, and so the others' entity of it, gives
    /// the ability. A player shows its use of one to the others by that id (`BeginInteraction`,
    /// s7-net-events section 7.4).
    #[must_use]
    pub fn bar(&self, class: i64, ids: &OwnIds) -> Vec<(String, u64)> {
        self.bar_at(class, START_LEVEL.unsigned_abs(), ids)
    }

    /// [`PlayerBuilder::bar`] of a player at `level`: every class ability at its slot, the locked
    /// ones too but none its level took away, without gem swaps ([`PlayerBuilder::usable_bar_at`]
    /// has them).
    #[must_use]
    pub fn bar_at(&self, class: i64, level: u64, ids: &OwnIds) -> Vec<(String, u64)> {
        let none = BTreeMap::new();
        self.layout(class, level, self.chosen(None), &none, false, ids)
            .bar
            .into_iter()
            .map(|(_, item, id)| (item.path.clone(), u64::try_from(id).unwrap_or(0)))
            .collect()
    }

    /// [`PlayerBuilder::bar_at`] with `swaps` in place ([`PlayerProfile::swaps`]) and with
    /// `tiers` its tier items ([`PlayerProfile::tiers`]), the collectables `choices` chose
    /// ([`PlayerProfile::selected`], [`PlayerProfile::collected`]; the defaults without it), as
    /// its built bar has them, without the items `level` has not unlocked: what the player can
    /// begin and wear.
    #[must_use]
    pub fn usable_bar_at(
        &self,
        class: i64,
        level: u64,
        choices: Option<&PlayerProfile>,
        swaps: &BTreeMap<String, Equippable>,
        tiers: bool,
        ids: &OwnIds,
    ) -> Vec<(String, u64)> {
        let bar = self.usable_bar_typed(class, level, choices, swaps, tiers, ids);
        bar.into_iter().map(|(path, id, _)| (path, id)).collect()
    }

    /// [`PlayerBuilder::usable_bar_at`] with each item's slot type, its 0x82 f0 (a cave explorer's
    /// locks go by it, `host::WorldHost::usable_bar`).
    #[must_use]
    pub fn usable_bar_typed(
        &self,
        class: i64,
        level: u64,
        choices: Option<&PlayerProfile>,
        swaps: &BTreeMap<String, Equippable>,
        tiers: bool,
        ids: &OwnIds,
    ) -> Vec<(String, u64, Option<usize>)> {
        let chosen = self.chosen(choices);
        let Layout { bar, locked } = self.layout(class, level, chosen, swaps, tiers, ids);
        bar.into_iter()
            .filter(|(slot, _, _)| !locked.contains(slot))
            .map(|(_, item, id)| {
                let id = u64::try_from(id).unwrap_or(0);
                (item.path.clone(), id, item.slot_type)
            })
            .collect()
    }

    /// 0x194's in-place change, of `profile`'s bar, of the count shown by each item fed by a pool
    /// of `kinds` (`<0x174 f0>` alone in its slot, a pick's form, which keeps the entity), when its
    /// bar holds one ([`PlayerBuilder::with_charges`]): sent with the pool's 0x1CC (OBSERVED, every
    /// drink and refill of the goldens, to the owner and the others alike).
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the schema lacks the fields, a bug here.
    pub fn charges_patch(
        &self,
        profile: &PlayerProfile,
        kinds: &[u32],
    ) -> Result<Option<Vec<u8>>, BuildError> {
        let ids = OwnIds {
            entity: 0,
            embedded: Vec::new(),
        };
        let (class, level, chosen) = (
            profile.active_class,
            profile.level(),
            self.chosen(Some(profile)),
        );
        let layout = self.layout(class, level, chosen, &profile.swaps, profile.tiers, &ids);
        let mut bar = Delta::new(0x194)?;
        for (index, item, _) in &layout.bar {
            let fuel = self.charged.get(&tables::prefab_key(&item.path));
            let fuel = fuel.and_then(|charges| u32::try_from(charges.fuel).ok());
            let Some(shown) = fuel
                .filter(|fuel| kinds.contains(fuel))
                .and_then(|_| self.charges_of(item, profile))
            else {
                continue;
            };
            let patch = patched_slot(vec![(tables::ITEM_CHARGES_COMPONENT, item_charges(shown)?)]);
            bar.set_index(0, BAR_SLOTS as u64, *index as u64, patch)?;
        }
        Ok((!bar.is_empty()).then(|| bar.encode()))
    }

    /// The slot type at which [`PlayerBuilder::usable_bar_at`]'s bar binds the item `path`, its
    /// 0x82 f0; `None` for one off that bar.
    #[must_use]
    pub fn usable_slot_type(
        &self,
        class: i64,
        level: u64,
        swaps: &BTreeMap<String, Equippable>,
        tiers: bool,
        path: &str,
    ) -> Option<i64> {
        let Layout { bar, locked } = self.bare_layout(class, level, swaps, tiers);
        let path = tables::prefab_key(path);
        let mut usable = bar.into_iter().filter(|(slot, ..)| !locked.contains(slot));
        let (_, item, _) = usable.find(|(_, item, _)| tables::prefab_key(&item.path) == path)?;
        item.slot_type.and_then(|t| i64::try_from(t).ok())
    }

    /// The items a switch to class `class` at `level` starts the cooldowns of
    /// ([`libretrv_world::Registry::switch_cooldowns`]): for each of slot types 1, 2 and 3 in order
    /// (`SWITCH_SLOT_TYPES`), the first item of that slot type on the bar `swaps` and `tiers` lay
    /// out ([`PlayerBuilder::usable_bar_at`]), a gem's swap too, unless the level has not unlocked
    /// it (FACT: the bar's item, a locked one skipped, `FUN_1406479d0`), with `tiers` a fuel
    /// picker's tier items after it (FACT, its 0x1D0 list, `FUN_1406dd9a0`), each once (ours).
    #[must_use]
    pub fn switch_slots(
        &self,
        class: i64,
        level: u64,
        swaps: &BTreeMap<String, Equippable>,
        tiers: bool,
    ) -> Vec<String> {
        let Layout { bar, locked } = self.bare_layout(class, level, swaps, tiers);
        let mut slots = Vec::new();
        for &t in &SWITCH_SLOT_TYPES {
            let t = usize::try_from(t).ok();
            let found = bar.iter().find(|(_, item, _)| item.slot_type == t);
            let Some((_, item, _)) = found.filter(|(slot, ..)| !locked.contains(slot)) else {
                continue;
            };
            slots.push(item.path.clone());
            let held = self.tiers.items.get(&tables::prefab_key(&item.path));
            for tier in held.filter(|_| tiers).into_iter().flatten() {
                if !slots.contains(&tier.path) {
                    slots.push(tier.path.clone());
                }
            }
        }
        slots
    }

    /// The bar `swaps` and `tiers` lay out for class `class` at `level`, with no ids and nothing
    /// chosen: what its slots bind ([`PlayerBuilder::usable_slot_type`],
    /// [`PlayerBuilder::switch_slots`]).
    fn bare_layout<'a>(
        &'a self,
        class: i64,
        level: u64,
        swaps: &'a BTreeMap<String, Equippable>,
        tiers: bool,
    ) -> Layout<'a> {
        let ids = OwnIds {
            entity: 0,
            embedded: Vec::new(),
        };
        self.layout(class, level, self.chosen(None), swaps, tiers, &ids)
    }

    /// The base stats.
    #[must_use]
    pub fn stats(&self) -> &BaseStats {
        &self.stats
    }

    /// The player's own entity, as `WORLD_LOCAL_PLAYER_LOADED` field 2 carries it; `social_id` is
    /// the id the client compares with friend lists and owner ids (the local account id).
    ///
    /// # Errors
    ///
    /// [`BuildError`] when a body does not fit the client's class, which is a bug here.
    pub fn own(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
        social_id: i64,
    ) -> Result<Vec<u8>, BuildError> {
        self.entity(profile, ids, social_id, self.full_health(profile))
    }

    /// The most health `profile`'s player has: stat 2 of its stats, else of the base stats.
    fn full_health(&self, profile: &PlayerProfile) -> f64 {
        profile
            .stats
            .as_ref()
            .map_or_else(|| f64::from(self.stats.max_health()), StatSheet::max_health)
    }

    /// The most energy `profile`'s player has: stat 3 of its stats, else of the base stats. The
    /// official own entity carried it as its current energy, its class's records and gear in it
    /// (OBSERVED, the goldens' own entities, counts only).
    fn full_energy(&self, profile: &PlayerProfile) -> f32 {
        profile
            .stats
            .as_ref()
            .map_or_else(|| self.stats.max_energy(), StatSheet::max_energy)
    }

    /// The entity other players get of the player (module docs), as `WORLD_PLAYER_FULL_DATA`
    /// field 1 carries it: its own entity ([`PlayerBuilder::own`]) with the profile's current
    /// health in 0x02 field 22 (full when it has none) and its facing in 0x2E field 6, without
    /// what only its owner gets ([`libretrv_entity::others_view`]). The ids are the own entity's, so
    /// that every client names the player's abilities alike.
    ///
    /// # Errors
    ///
    /// [`PlayerBuilderError::Build`] when a body does not fit the client's class and
    /// [`PlayerBuilderError::Read`] when one does not read back, both bugs here.
    pub fn others_entity(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
        social_id: i64,
    ) -> Result<Vec<u8>, PlayerBuilderError> {
        let health = profile
            .health
            .filter(|health| health.is_finite())
            .unwrap_or_else(|| self.full_health(profile));
        let own = self.entity(profile, ids, social_id, health)?;
        Ok(libretrv_entity::others_view(&own)?)
    }

    /// The components a class switch rewrites ([`PlayerBuilder::class_switch`]) as the other
    /// players get them, for a `WORLD_ENTITY_UPDATE` of the player's entity: each body without
    /// what only its owner gets ([`libretrv_entity::others_body`]), so 0x14 holds the active class
    /// alone and the others are the switcher's. Each is the body the others' entity
    /// ([`PlayerBuilder::others_entity`]) then holds.
    ///
    /// # Errors
    ///
    /// As [`PlayerBuilder::others_entity`].
    pub fn class_change_components(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
    ) -> Result<Vec<(u64, Vec<u8>)>, PlayerBuilderError> {
        self.class_switch(profile, ids)?
            .into_iter()
            .map(|(wire, body)| Ok((wire, libretrv_entity::others_body(wire, &body)?)))
            .collect()
    }

    /// The own entity with `health` as the current health.
    fn entity(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
        social_id: i64,
        health: f64,
    ) -> Result<Vec<u8>, BuildError> {
        let id = i64::try_from(ids.entity).unwrap_or(i64::MAX);
        let mut layout = self.layout(
            profile.active_class,
            profile.level(),
            self.chosen(Some(profile)),
            &profile.swaps,
            profile.tiers,
            ids,
        );
        self.explorer_locks(profile, &mut layout);
        let mut by_class: BTreeMap<u64, Body> = self
            .class_bodies(profile, &layout)?
            .into_iter()
            .map(|body| (body.wire(), body))
            .collect();
        let mut entity = EntityBuilder::new(PLAYER_KIND, id);
        for (wire, sections) in OWN_COMPONENTS {
            // A cave explorer's parts over the builder's (G2a, 0x35C and the rest).
            if let Some(parts) = &profile.explorer
                && let Some(body) = explorer::dress(parts, wire, &mut by_class, health)?
            {
                entity.push(&body);
                continue;
            }
            if let Some(body) = by_class.remove(&wire) {
                entity.push(&body);
                continue;
            }
            if let Some(container) = container_of(&profile.inventory, wire) {
                if container.kind() == ContainerKind::Class {
                    entity.push(&self.class_inventory(profile, container)?);
                } else {
                    let mut body = protocol::container_body(container, &self.items)?;
                    // A cave explorer's bound modules and companion as its entry shows them.
                    if let Some(parts) = &profile.explorer {
                        explorer::dress_items(parts, &mut body)?;
                    }
                    entity.push(&body);
                }
                continue;
            }
            match wire {
                0x00 => {
                    entity.push_raw(
                        wire,
                        entity_section(
                            &profile.name,
                            social_id.max(1),
                            profile.loot_all_rarity,
                            profile.privilege,
                            profile.patron,
                            profile.flags.flagged,
                            &profile.name_colours,
                        ),
                    );
                }
                // Its tutorial steps; the client's default 0 for none (`host`'s `prefs`).
                TUTORIAL_COMPONENT if profile.flags.tutorial != 0 => {
                    let mut body = Body::new(wire)?;
                    body.set(0, Val::I64(profile.flags.tutorial))?;
                    entity.push(&body);
                }
                0x1bc => {
                    entity.push(&self.collections(profile, self.knows_recipes(profile))?);
                }
                // Its clubs; the client's defaults for none.
                protocol::clubs::CLUB_COMPONENT => {
                    match protocol::clubs::badge_body(&profile.club_badge)? {
                        Some(body) => {
                            entity.push(&body);
                        }
                        None => {
                            entity.push_raw(wire, ends(sections));
                        }
                    }
                }
                FLASK_USER => {
                    entity.push(&self.flask_user(profile)?);
                }
                protocol::CONVEYANCE_COMPONENT => {
                    // Its weapons shown while it rides, f3 (`host`'s `prefs`).
                    let shown = profile.flags.weapons_visible;
                    let body = match (&profile.mount, shown) {
                        (Some(mount), _) => Some(mount.body()),
                        (None, true) => Some(Body::new(wire)?),
                        (None, false) => None,
                    };
                    match body {
                        Some(mut body) => {
                            if shown {
                                body.set(3, Val::Bool(true))?;
                            }
                            entity.push(&body);
                        }
                        None => {
                            entity.push_raw(wire, ends(sections));
                        }
                    }
                }
                protocol::CRAFTING_COMPONENT => {
                    entity.push_raw(wire, protocol::crafting_body(&profile.crafting)?);
                }
                protocol::CORNERSTONES_COMPONENT => {
                    entity.push(&protocol::cornerstones_body(
                        ids.entity,
                        &profile.name,
                        &profile.cornerstones,
                    )?);
                }
                MASTERY | GEODE_MASTERY | PVP_MASTERY => {
                    let shown = match wire {
                        MASTERY => profile.mastery.as_ref(),
                        GEODE_MASTERY => profile.geode_mastery.as_ref(),
                        _ => profile.pvp_mastery.as_ref(),
                    };
                    match shown {
                        Some(mastery) => {
                            entity.push(&mastery_component(wire, mastery)?);
                        }
                        None => {
                            entity.push_raw(wire, ends(sections));
                        }
                    }
                }
                OBJECTIVES_COMPONENT => match &profile.objectives {
                    Some(body) => {
                        entity.push_raw(wire, body.clone());
                    }
                    None => {
                        entity.push(&objectives_body()?);
                    }
                },
                protocol::CHAOS_FACTOR_COMPONENT
                    if profile.chaos_factor != super::ChaosFactorShown::default() =>
                {
                    entity.push(&protocol::chaos_factor_body(profile.chaos_factor)?);
                }
                protocol::TITLES_COMPONENT if !profile.titles.is_empty() => {
                    entity.push_raw(wire, profile.titles.clone());
                }
                TOWER_COMPONENT
                    if !profile.tower.is_empty() || !profile.delve_records.is_empty() =>
                {
                    let mut body = tower_body(&profile.tower)?;
                    profile.delve_records.put(&mut body)?;
                    entity.push(&body);
                }
                protocol::FUEL_COMPONENT if !profile.fuel.is_empty() => {
                    entity.push(&protocol::fuel_body(&profile.fuel)?);
                }
                protocol::KARMA if !profile.karma.is_empty() => {
                    entity.push(&protocol::karma_body(&profile.karma)?);
                }
                protocol::ITEM_EXPANSIONS if !profile.item_expansions.is_empty() => {
                    entity.push(&protocol::item_expansions_body(&profile.item_expansions)?);
                }
                protocol::STORE_COMPONENT
                    if profile.wallet != Wallet::default()
                        || !profile.entitlements.is_empty()
                        || profile.flash
                        || profile.referrals > 0
                        || !profile.npc_purchases.is_empty() =>
                {
                    let mut store = protocol::wallet_body(&profile.wallet, &profile.entitlements)?;
                    if profile.flash {
                        store.set(14, Val::Bool(true))?;
                    }
                    if profile.referrals > 0 {
                        let referrals = Val::Int(i64::from(profile.referrals));
                        store.set(protocol::REFERRALS_FIELD, referrals)?;
                    }
                    if !profile.npc_purchases.is_empty() {
                        let counts = protocol::npc_purchase_counts(&profile.npc_purchases);
                        store.set(protocol::NPC_PURCHASES_FIELD, counts)?;
                    }
                    entity.push(&store);
                }
                protocol::STAR_BAR_COMPONENT => match &profile.star_bar {
                    Some(shown) => {
                        entity.push(&protocol::star_bar_body(shown)?);
                    }
                    None => {
                        entity.push_raw(wire, ends(sections));
                    }
                },
                // The own entity's alone: the others' 0x250 stays END (OBSERVED).
                protocol::challenges::CHALLENGES_COMPONENT => match &profile.challenges {
                    Some(shown) => {
                        entity.push(&protocol::challenges::challenges_body(shown)?);
                    }
                    None => {
                        entity.push_raw(wire, ends(sections));
                    }
                },
                protocol::PROGRESSION_COMPONENT if !profile.progression.is_empty() => {
                    entity.push(&protocol::progression_body(&profile.progression)?);
                }
                protocol::TOMES_COMPONENT => match &profile.tomes {
                    Some(tomes) => {
                        entity.push(&protocol::tomes_body(tomes)?);
                    }
                    None => {
                        entity.push_raw(wire, ends(sections));
                    }
                },
                protocol::LOGIN_REWARDS_COMPONENT => match &profile.login_rewards {
                    Some((days, schedule)) => {
                        entity.push(&protocol::login_rewards_body(days, *schedule)?);
                    }
                    None => {
                        entity.push_raw(wire, ends(sections));
                    }
                },
                protocol::METRICS_COMPONENT if profile.metrics.is_some() => {
                    let values = profile.metrics.as_deref().unwrap_or_default();
                    entity.push(&protocol::metrics_body(values)?);
                }
                protocol::SOULS_COMPONENT if !profile.souls.is_empty() => {
                    entity.push(&protocol::souls_body(&profile.souls)?);
                }
                protocol::LEADERBOARDS_COMPONENT => match &profile.board_favorites {
                    Some(favorites) => {
                        entity.push(&protocol::board_favorites_body(favorites)?);
                    }
                    None => {
                        entity.push_raw(wire, ends(sections));
                    }
                },
                protocol::CLAIMS_COMPONENT if !profile.claims.is_empty() => {
                    entity.push(&protocol::claims_body(&profile.claims)?);
                }
                protocol::DECONSTRUCTED if !profile.deconstructed.is_empty() => {
                    let records = &profile.deconstructed;
                    entity.push(&protocol::deconstructed_body(records, &self.items)?);
                }
                look::STYLES => {
                    entity.push(&look::styles_body(profile)?);
                }
                costume::COSTUME => {
                    entity.push(&costume::costume_body(profile, |class| {
                        self.worn_name(profile, class)
                    })?);
                }
                costume::EFFECTS => {
                    entity.push(&self.effects(profile)?);
                }
                look::HEAD => {
                    if let Some(look) = self.look(profile) {
                        entity.push(&look.head()?);
                    } else {
                        entity.push_raw(wire, ends(sections));
                    }
                }
                protocol::QUICK_SLOT_COMPONENT => {
                    entity.push(&protocol::quick_slots_body(
                        profile.inventory.quick_slots(),
                    )?);
                }
                0x2e => {
                    entity.push(&transform(profile.position, profile.facing, self.scale)?);
                }
                0x2a => {
                    let mut body = Body::new(0x2a)?;
                    body.set(0, Val::Floats(PLAYER_BOUNDS.to_vec()))?;
                    entity.push(&body);
                }
                0x22 => {
                    let mut body = Body::new(0x22)?;
                    body.set(2, Val::Int(MOTION_MODE))?;
                    entity.push(&body);
                }
                wires::TEAM => {
                    let mut body = Body::new(wires::TEAM)?;
                    body.set(0, Val::I64(0))?
                        .set(1, Val::I64(protocol::PLAYER_TEAM))?
                        .set(2, Val::I64(0))?
                        .set(3, Val::I64(0))?;
                    entity.push(&body);
                }
                0x02 => {
                    entity.push(&health_body(health, self.full_energy(profile))?);
                }
                0x0e => match &profile.stats {
                    Some(stats) => {
                        entity.push(&protocol::stats_body(stats)?);
                    }
                    None => {
                        let mut body = Body::new(0x0e)?;
                        body.set(
                            0,
                            Val::List(self.stats.0.iter().map(|v| Val::F32(*v)).collect()),
                        )?;
                        entity.push(&body);
                    }
                },
                _ => {
                    entity.push_raw(wire, ends(sections));
                }
            }
        }
        Ok(entity.assemble())
    }

    /// The components a class decides, whole, for a player now in `profile.active_class`, as
    /// `(wire, body)` pairs for a `WORLD_ENTITY_UPDATE` of the own entity: the class progression,
    /// the rig, the animation set, the head's scale, the ability bar and the bindings. A switch
    /// from a class the player held sends what changed alone ([`PlayerBuilder::changes`]); this
    /// is for one from a class without a wire number, whose bar trvd cannot compare. FACT: the
    /// client derives none of them from `SetClass`; the authority writes the class progression,
    /// the skeleton, the animation set, the gear's bindings and the bar (entities.md section 7,
    /// player-build.md section 2). The abilities get the ids of `ids`.
    ///
    /// The class inventory stays as it is: every class's gear is held at once, each at its
    /// class's slots, and the bindings move to the new class's (docs/research/gear-inventory.md
    /// section 2.4). The official update also patched the old and the new class's filled slots in
    /// place, each keeping its entity, with the items' looks (OBSERVED, the same section);
    /// INFERRED that the class's styles were put on again there, which trvd's items have none
    /// of.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when a body does not fit the client's class, which is a bug here.
    pub fn class_switch(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
    ) -> Result<Vec<(u64, Vec<u8>)>, BuildError> {
        let layout = self.layout(
            profile.active_class,
            profile.level(),
            self.chosen(Some(profile)),
            &profile.swaps,
            profile.tiers,
            ids,
        );
        Ok(self
            .class_bodies(profile, &layout)?
            .iter()
            .map(|body| (body.wire(), body.encode()))
            .collect())
    }

    /// The class progression of the player (0x14): each owned class's level and experience, as a
    /// `WORLD_ENTITY_UPDATE` of the own entity carries it after experience it gained.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the body does not fit the client's class, a bug here.
    pub fn class_progress_body(&self, profile: &PlayerProfile) -> Result<Vec<u8>, BuildError> {
        Ok(class_progress(profile)?.encode())
    }

    /// The body of a mastery component `wire`, [`MASTERY`], [`GEODE_MASTERY`] or [`PVP_MASTERY`],
    /// of `mastery` for the own entity.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the body does not fit the client's class, a bug here.
    pub fn mastery_body(&self, wire: u64, mastery: &MasteryShown) -> Result<Vec<u8>, BuildError> {
        Ok(mastery_component(wire, mastery)?.encode())
    }

    /// What changes of the player's entity when the player of `before`, whose own entity got
    /// `before_ids`, becomes the player of `after` with `after_ids`: a level up, a newly chosen
    /// collectable, a gem's swap or a class switch (module docs). Each item that stays keeps its
    /// slot and its id, and only what differs goes:
    ///
    /// - 0x194: a delta of the bar slots whose item or id changed, each slot whole (an item with
    ///   its id, or empty), as the official answer to `Equip` patched one element and the
    ///   official switch the elements of the class's items, leaving the generic abilities
    ///   untouched (OBSERVED);
    /// - 0x84: a delta of the bindings that changed, and of the slot type of each item placed
    ///   anew even when its binding stays, as that answer rebound the new item's slot type;
    /// - after a class switch, 0x52 (the animation set) whole;
    /// - 0x50 (the rig) and 0x178 (the head's scale) whole when the class or the level's skin
    ///   did;
    /// - 0x14 whole when the class progression changed, for the own entity, and for the others
    ///   as their view of it (the active class alone) when the active class did; 0x1BC whole,
    ///   owner-only, when the collections did, with the recipes (field 1) only when they did;
    ///   0xA6 field 8 whole, owner-only, when what the account owns of the store did; 0x22E
    ///   whole, owner-only, when the emblems in the flask did.
    ///
    /// # Errors
    ///
    /// As [`PlayerBuilder::others_entity`].
    pub fn changes(
        &self,
        before: &PlayerProfile,
        before_ids: &OwnIds,
        after: &PlayerProfile,
        after_ids: &OwnIds,
    ) -> Result<Changes, PlayerBuilderError> {
        let class = after.active_class;
        let switched = before.active_class != class;
        let mut old = self.layout(
            before.active_class,
            before.level(),
            self.chosen(Some(before)),
            &before.swaps,
            before.tiers,
            before_ids,
        );
        let mut new = self.layout(
            class,
            after.level(),
            self.chosen(Some(after)),
            &after.swaps,
            after.tiers,
            after_ids,
        );
        self.explorer_locks(before, &mut old);
        self.explorer_locks(after, &mut new);
        let mut changes = Changes::default();
        let progress = class_progress(after)?.encode();
        if class_progress(before)?.encode() != progress {
            if switched {
                let seen = libretrv_entity::others_body(0x14, &progress)?;
                changes.others.push((0x14, seen));
            }
            changes.own.push((0x14, progress));
        }
        let formed = before.form != after.form;
        if (switched || formed)
            && let Some(set) = self.animation_set(after)
        {
            let mut animation = Body::new(0x52)?;
            animation.set(0, Val::Str(set.to_owned()))?;
            changes.both(0x52, animation.encode());
        }
        if footsteps(before) != footsteps(after) {
            let (kind, sounds) = footsteps(after);
            let mut steps = Delta::new(FOOTSTEPS)?;
            steps.set(0, Val::Int(kind))?;
            if sounds != footsteps(before).1 {
                steps.set(7, step_sounds(&sounds))?;
            }
            changes.both(FOOTSTEPS, steps.encode());
        }
        let (mut bar, mut seen_bar) = (Delta::new(0x194)?, Delta::new(0x194)?);
        let mut placed = Vec::new();
        for index in 0..BAR_SLOTS {
            let (was, now) = (
                old.held(index, &before.picks),
                new.held(index, &after.picks),
            );
            if was == now {
                continue;
            }
            let (own, seen) = match (&was, new.bar.iter().find(|(slot, _, _)| *slot == index)) {
                // The same item, locked or unlocked now, or playing another: changed in place,
                // keeping its entity and its id, the item core's lock
                // (client-crashes.md), and for the owner the 0x144, the others
                // getting an empty change (INFERRED, the official 0x12E swaps' touches).
                (Some((path, id, was_locked, was_pick)), Some((_, item, new_id)))
                    if *path == item.path && id == new_id =>
                {
                    let locked = new.locked.contains(&index);
                    let mut seen = Vec::new();
                    if *was_locked != locked {
                        seen.push((ITEM_CORE, item_lock(locked)?));
                    }
                    let mut own = seen.clone();
                    let plays = now.as_ref().and_then(|now| now.3);
                    if let Some(plays) = plays.filter(|plays| *was_pick != Some(*plays)) {
                        own.push((tables::VARIANT_COMPONENT, item_pick(plays)?));
                    }
                    (patched_slot(own), patched_slot(seen))
                }
                (_, Some((_, item, id))) => {
                    placed.extend(item.slot_type);
                    let pick = pick_of(item, &after.picks);
                    let locked = new.locked.contains(&index);
                    let (charges, throw) =
                        (self.charges_of(item, after), after.form_throw.as_ref());
                    let whole = slot(item, *id, (locked, pick), charges, throw)?;
                    (whole.clone(), whole)
                }
                (_, None) => (protocol::empty_slot(), protocol::empty_slot()),
            };
            bar.set_index(0, BAR_SLOTS as u64, index as u64, own)?;
            seen_bar.set_index(0, BAR_SLOTS as u64, index as u64, seen)?;
        }
        if !bar.is_empty() {
            changes.own.push((0x194, bar.encode()));
            changes.others.push((0x194, seen_bar.encode()));
        }
        // The emblems' 0x22E, whole and the owner's alone (OBSERVED in the reply to an `Equip` on
        // 0x22E, between the bar and the binding; the update frames it after the class switch's
        // leading components).
        let flask = self.flask_user(after)?.encode();
        if self.flask_user(before)?.encode() != flask {
            changes.own.push((FLASK_USER, flask));
        }
        self.restyle_changes(before, after, &mut changes)?;
        let look = match (self.look(before), self.look(after)) {
            (Some(was), Some(now)) => now.delta(&was)?,
            (None, Some(now)) => protocol::LookDelta {
                rig: Some(now.rig()?.encode()),
                face_hide: Some(now.face_hide()),
                head: Some(now.head()?.encode()),
            },
            _ => protocol::LookDelta::default(),
        };
        // A class switch sends its rig whole: the official switch replaced every part (OBSERVED,
        // docs/research/gear-items.md section 3.4).
        let rig = match self.look(after) {
            Some(now) if switched => Some(now.rig()?.encode()),
            _ => look.rig,
        };
        if let Some(rig) = rig {
            changes.both(look::RIG, rig);
        }
        let worn = |profile: &PlayerProfile| {
            self.worn_skin(profile, profile.active_class)
                .map(|(name, _)| name.to_owned())
        };
        if let Some(choices) = costume::costume_change(
            before,
            |class| self.worn_name(before, class),
            after,
            |class| self.worn_name(after, class),
        )? {
            changes.both(costume::COSTUME, choices);
        }
        // A form's edge tells 0x178 whole when it changes the body
        // ([`PlayerBuilder::attachments`]).
        let encoded = |profile| Ok::<_, BuildError>(self.attachments(profile)?.map(|b| b.encode()));
        let body = before.form != after.form && encoded(before)? != encoded(after)?;
        if (switched || body || worn(before) != worn(after))
            && let Some(attachments) = self.attachments(after)?
        {
            changes.both(costume::ATTACHMENTS, attachments.encode());
        }
        let effects = self.effects(after)?.encode();
        if self.effects(before)?.encode() != effects {
            // A boat's ride alone changes its mappings in part, as the official ride did.
            let own = self.own_effects(after);
            let change = if self.own_effects(before) == own {
                let first = own.iter().map(|mine| mine.particles.len() as u64).sum();
                costume::boat_change(first, &before.boat, &after.boat)?.encode()
            } else {
                effects
            };
            changes.both(costume::EFFECTS, change);
        }
        let (was, now) = (bindings(&old, before), bindings(&new, after));
        let mut equipment = Delta::new(0x84)?;
        for t in 0..SLOT_TYPES {
            if was[t] != now[t] || placed.contains(&t) {
                equipment.set_index(0, SLOT_TYPES as u64, t as u64, Val::Int(now[t]))?;
            }
        }
        if let Some(hide) = look.face_hide {
            equipment.set_index(
                2,
                SLOT_TYPES as u64,
                slot_type::FACE.unsigned_abs(),
                Val::Int(hide),
            )?;
        }
        if !equipment.is_empty() {
            changes.both(0x84, equipment.encode());
        }
        if let Some(styles) = look::styles_change(before, after)? {
            changes.both(look::STYLES, styles);
        }
        if let Some(head) = look.head {
            changes.both(look::HEAD, head);
        }
        // The recipes go only when they changed: over 4,000 ids, which the client keeps while a
        // 0x1BC change leaves field 1 out (OBSERVED: no official 0x1BC update carried it).
        let recipes = before.recipes != after.recipes;
        let collections = self.collections(after, recipes)?.encode();
        if recipes || self.collections(before, false)?.encode() != collections {
            changes.own.push((0x1bc, collections));
        }
        if before.entitlements != after.entitlements {
            let held = protocol::entitlements_body(&after.entitlements)?;
            changes.own.push((protocol::STORE_COMPONENT, held.encode()));
        }
        if before.chaos_factor != after.chaos_factor {
            let shown = protocol::chaos_factor_body(after.chaos_factor)?;
            changes
                .own
                .push((protocol::CHAOS_FACTOR_COMPONENT, shown.encode()));
        }
        if before.patron != after.patron {
            let mut patron = Body::new(0x00)?;
            patron.set_in(1, 26, Val::Int(after.patron))?;
            changes.own.push((0x00, patron.encode()));
        }
        // The titles whole to the owner, the worn ones to the others when they changed; the
        // name colours to all. No titles is the empty list, which clears the client's.
        if before.titles != after.titles {
            let whole = |titles: &Vec<u8>| match titles.is_empty() {
                true => protocol::titles_body(&[], "", ""),
                false => titles.clone(),
            };
            let (was, now) = (whole(&before.titles), whole(&after.titles));
            let seen = |body: &[u8]| libretrv_entity::others_body(protocol::TITLES_COMPONENT, body);
            let (seen_was, seen_now) = (seen(&was)?, seen(&now)?);
            changes.own.push((protocol::TITLES_COMPONENT, now));
            if seen_was != seen_now {
                changes.others.push((protocol::TITLES_COMPONENT, seen_now));
            }
        }
        if before.name_colours != after.name_colours {
            let (colours, preferred) = &after.name_colours;
            changes.both(0x00, protocol::name_colours_update(colours, *preferred));
        }
        Ok(changes)
    }

    /// The class inventory's pieces of `after` whose style differs from `before`'s while they
    /// stay where they were, changed in place (`01 00`): the owner gets the components of the look
    /// they show now (0x4A and 0x62, the style's or their own), the others the change with no
    /// component, as the official server sent a style's (OBSERVED, docs/research/gear-items.md
    /// section 3.4). A piece that moved goes with its container's delta.
    fn restyle_changes(
        &self,
        before: &PlayerProfile,
        after: &PlayerProfile,
        changes: &mut Changes,
    ) -> Result<(), BuildError> {
        let (was, now) = (self.looks.restyled(before), self.looks.restyled(after));
        if was == now {
            return Ok(());
        }
        let (Some(held_before), Some(held)) = (
            before.inventory.container(ContainerKind::Class),
            after.inventory.container(ContainerKind::Class),
        ) else {
            return Ok(());
        };
        let size = held.len() as u64;
        let mut own = Delta::new(0x1c0)?;
        let mut others = Delta::new(0x1c0)?;
        let slots: BTreeSet<usize> = was.keys().chain(now.keys()).copied().collect();
        for at in slots {
            if was.get(&at) == now.get(&at) {
                continue;
            }
            let stayed = match (held_before.get(at), held.get(at)) {
                (Some(old), Some(new)) => old.item.id == new.item.id,
                _ => false,
            };
            if !stayed {
                continue;
            }
            let Some(shown) = now
                .get(&at)
                .cloned()
                .or_else(|| self.looks.own_restyle(after, at))
            else {
                continue;
            };
            let patch = |changes| Val::Obj(Obj::new().with(0, Val::Patch { changes }));
            own.set_index(0, size, at as u64, patch(shown.components()?))?;
            others.set_index(0, size, at as u64, patch(Vec::new()))?;
        }
        if !own.is_empty() {
            changes.own.push((0x1c0, own.encode()));
            changes.others.push((0x1c0, others.encode()));
        }
        Ok(())
    }

    /// The animation set `profile`'s player plays: its polymorph's, else its class's; `None` for
    /// a class the builder lacks.
    fn animation_set<'a>(&'a self, profile: &'a PlayerProfile) -> Option<&'a str> {
        let class = self.classes.get(&profile.active_class)?;
        let form = profile.form.as_ref().map(|form| form.animations.as_str());
        Some(form.unwrap_or(&class.look.animation_set))
    }

    /// The components the player's class decides (module docs).
    fn class_bodies(
        &self,
        profile: &PlayerProfile,
        layout: &Layout<'_>,
    ) -> Result<Vec<Body>, BuildError> {
        let mut bodies = vec![class_progress(profile)?];
        let look = self.look(profile);
        if let Some(look) = &look {
            bodies.push(look.rig()?);
        }
        if let Some(set) = self.animation_set(profile) {
            let mut animation = Body::new(0x52)?;
            animation.set(0, Val::Str(set.to_owned()))?;
            bodies.push(animation);
            if let Some(attachments) = self.attachments(profile)? {
                bodies.push(attachments);
            }
        }
        if profile.form.is_some() {
            let (kind, sounds) = footsteps(profile);
            let mut steps = Body::new(FOOTSTEPS)?;
            steps.set(0, Val::Int(kind))?;
            if sounds != tables::StepSounds::default() {
                steps.set(7, step_sounds(&sounds))?;
            }
            bodies.push(steps);
        }
        let charges = |item: &Equippable| self.charges_of(item, profile);
        let throw = profile.form_throw.as_ref();
        bodies.push(ability_bar(layout, &profile.picks, charges, throw)?);
        bodies.push(equipment(
            layout,
            profile,
            None,
            look.as_ref().map_or(0, Look::face_hide),
        )?);
        Ok(bodies)
    }

    /// The skin `profile`'s player wears in the class of wire number `class`, with its name: the
    /// costume it chose there (`super::costume`), else the class's skin of its level there.
    fn worn_skin(&self, profile: &PlayerProfile, class: i64) -> Option<(&str, &Skin)> {
        if let Some(chosen) = self.costumes.chosen(profile, class) {
            return Some(chosen);
        }
        let body = self.classes.get(&class)?;
        let level = u64::from(profile.progress_of(class).level);
        let (name, skin) = body.skins.get_key_value(body.look.skin_at(level)?)?;
        Some((name.as_str(), skin))
    }

    /// The name of the skin `profile`'s player wears in the class of wire number `class`, empty
    /// for a class the builder lacks (0x1AC field 1).
    fn worn_name(&self, profile: &PlayerProfile, class: i64) -> String {
        self.worn_skin(profile, class)
            .map(|(name, _)| name.to_owned())
            .unwrap_or_default()
    }

    /// The attachments 0x178 of `profile`'s player: the worn skin's parts, head scale and effect
    /// mappings (`super::costume`); in a polymorph the parts, head scale and mappings of the skin's
    /// body for the form's costume key (f15, else its skeleton f2: the Lunar Lancer's transform
    /// body, the Dracolyte's dragon, the Dino Tamer's dino), as the form's start dresses it again
    /// (FACT `FUN_1407293d0`, `FUN_140729120`, `FUN_14077dc40`, `FUN_14073ee90`); a form with
    /// parts of its own (a copied look's, [`Polymorph::copying`]) its parts alone, at a head scale
    /// of 1 with no mappings, as its start builds that body on every copy (FACT `FUN_14072afc0`,
    /// f18); the class's when the skin has no such body (ours: the exe takes the player prefab's,
    /// `FUN_14073eb80`); `None` without a skin.
    fn attachments(&self, profile: &PlayerProfile) -> Result<Option<Body>, BuildError> {
        let Some((_, skin)) = self.worn_skin(profile, profile.active_class) else {
            return Ok(None);
        };
        let form = profile.form.as_ref();
        let none = EffectMappings::default();
        if let Some(form) = form.filter(|form| !form.parts.is_empty()) {
            let parts: Vec<Part> = form.parts.iter().map(skin_part).collect();
            return costume::attachments_body(&parts, Some(1.0), &none).map(Some);
        }
        let (parts, head_scale, effects) = match form.and_then(|form| skin.creature(&form.costume))
        {
            // A body without a head scale draws its head at 0x178's own 1.0, which a form's
            // whole 0x178 then says, so that the class's scale is not kept.
            Some(body) => (&body.parts, body.head_scale.or(Some(1.0)), &body.effects),
            None => (&skin.parts, skin.head_scale, &skin.effects),
        };
        let parts: Vec<Part> = parts.iter().map(skin_part).collect();
        costume::attachments_body(&parts, head_scale, effects).map(Some)
    }

    /// The effect mappings 0x1CA of `profile`'s player: its own, then its boat's
    /// (`super::costume`).
    fn effects(&self, profile: &PlayerProfile) -> Result<Body, BuildError> {
        let mut mappings = self.own_effects(profile);
        mappings.push(&profile.boat);
        costume::effects_body(&mappings)
    }

    /// `profile`'s player's own effect mappings: its class's, its worn skin's, its secondary
    /// skins' (`super::costume`).
    fn own_effects(&self, profile: &PlayerProfile) -> Vec<&EffectMappings> {
        let class = profile.active_class;
        let skin = self.worn_skin(profile, class).map(|(_, skin)| skin);
        self.costumes.mappings(profile, class, skin)
    }

    /// The look of `profile`'s player (`super::look`): on its class's skeleton, the parts of its
    /// gear and of the skin it wears (its costume, else the skin of its level), the head's hat and
    /// face and the face a helmet hides; `None` for a class the builder lacks. In a polymorph
    /// ([`PlayerProfile::form`]) its rig is the form's skeleton with the parts of the skin's body
    /// for its costume alone, the head and the face's hide as they were (the Dracolyte's), but the
    /// head not drawn when the form hides the hat and the face (`super::look`, 0xDC f4). Each
    /// body is `dressed`. While it fishes its pole's part comes after them all
    /// ([`PlayerProfile::pole`]).
    #[must_use]
    pub fn look(&self, profile: &PlayerProfile) -> Option<Look> {
        let body = self.classes.get(&profile.active_class)?;
        let skin = self
            .worn_skin(profile, profile.active_class)
            .map(|(_, skin)| skin);
        let parts: Vec<Part> = skin
            .map(|skin| dressed(&skin.parts, skin.head_scale).collect())
            .unwrap_or_default();
        let head_scale = skin.and_then(|skin| skin.head_scale).unwrap_or(1.0);
        let mut look = self
            .looks
            .look(profile, &body.look.skeleton, &parts, head_scale);
        if let Some(form) = &profile.form {
            let worn = skin.and_then(|skin| skin.creature(&form.costume));
            let worn = worn.filter(|_| form.parts.is_empty());
            let parts = worn
                .into_iter()
                .flat_map(|body| dressed(&body.parts, body.head_scale))
                .chain(form.parts.iter().map(skin_part));
            look = Look {
                skeleton: form.skeleton.clone(),
                parts: (0..).zip(parts).collect(),
                head: look::Head {
                    hidden: form.hides,
                    ..look.head
                },
                ..look
            };
        }
        // A fishing pole hangs after every other part (super::look's module docs).
        if !profile.pole.is_empty() {
            let key = look.parts.keys().next_back().map_or(0, |key| key + 1);
            let pole = Part {
                blueprint: profile.pole.clone(),
                ..Part::at(super::POLE_POINT)
            };
            look.parts.insert(key, pole);
        }
        Some(look)
    }

    /// The head's scale of `profile`'s player, its attachments' 0x178 f2 (`Self::attachments`):
    /// a polymorph's body's, else its worn skin's; 1, 0x178's own, without either.
    #[must_use]
    pub fn head_scale(&self, profile: &PlayerProfile) -> f32 {
        let Some((_, skin)) = self.worn_skin(profile, profile.active_class) else {
            return 1.0;
        };
        let form = profile.form.as_ref();
        if form.is_some_and(|form| !form.parts.is_empty()) {
            return 1.0;
        }
        let scale = match form.and_then(|form| skin.creature(&form.costume)) {
            Some(body) => body.head_scale,
            None => skin.head_scale,
        };
        scale.unwrap_or(1.0)
    }

    /// The parts the skin `profile`'s player wears in its class hangs on a creature of
    /// `skeleton` (its abilities' minions, `libretrv_content::tables::Skin::creature`, `dressed`),
    /// empty when it dresses none; without the priorities, as the official plants' births
    /// (OBSERVED 9 of 9 in golden C).
    #[must_use]
    pub fn creature_parts(&self, profile: &PlayerProfile, skeleton: &str) -> Vec<Part> {
        self.worn_skin(profile, profile.active_class)
            .and_then(|(_, skin)| skin.creature(skeleton))
            .into_iter()
            .flat_map(|body| dressed(&body.parts, body.head_scale))
            .map(|part| Part {
                priorities: Vec::new(),
                ..part
            })
            .collect()
    }

    /// The part an armed summon of `profile`'s player carries (a 0x16E's f8): the blueprint its
    /// look shows at its class's first weapon entry, empty while its weapon is hidden, at
    /// `AP_weapon` in the entry's mode (FACT `FUN_14079f270`, `FUN_14077daa0`); `None` for a
    /// class without one.
    #[must_use]
    pub fn summoned_weapon(&self, profile: &PlayerProfile) -> Option<Part> {
        let entry = self.looks.weapon_entry(profile.active_class)?;
        let look = self.look(profile)?;
        let shown = look
            .parts
            .values()
            .find(|part| part.point.eq_ignore_ascii_case(&entry.part));
        Some(Part {
            blueprint: shown.map(|part| part.blueprint.clone()).unwrap_or_default(),
            mode: entry.part_mode,
            ..Part::at("AP_weapon")
        })
    }

    /// The class inventory of `profile`'s player with every class's styled pieces showing their
    /// style (`super::look`).
    fn class_inventory(
        &self,
        profile: &PlayerProfile,
        container: &Container,
    ) -> Result<Body, BuildError> {
        let extra = self.looks.restyled(profile);
        protocol::container_body_with(container, &extra, &self.items)
    }

    /// The looks a style puts over the class inventory's pieces of `profile`'s player, by local
    /// slot, for the deltas that place them.
    #[must_use]
    pub fn restyled(&self, profile: &PlayerProfile) -> protocol::SlotOverrides {
        self.looks.restyled(profile)
    }
}

/// A skin body's `parts` as a rig hangs them: one at a [`tables::HEAD_POINTS`] point at the body's
/// `head_scale` (1 when unset), not its own (FACT `FUN_14073e820`).
fn dressed(parts: &[SkinPart], head_scale: Option<f32>) -> impl Iterator<Item = Part> + '_ {
    let head = |point: &str| (tables::HEAD_POINTS.iter()).any(|p| p.eq_ignore_ascii_case(point));
    parts.iter().map(skin_part).map(move |mut part| {
        if head(&part.point) {
            part.scale = head_scale.unwrap_or(1.0);
        }
        part
    })
}

/// A skin's part as the rig holds it.
fn skin_part(part: &SkinPart) -> Part {
    Part {
        blueprint: part.model.clone(),
        point: part.attach_point.clone(),
        effects: part.extra.clone(),
        scale: part.scale,
        mode: 0,
        flag: part.flag,
        priorities: part.priorities.clone(),
    }
}

/// The own player's objectives (0x23A, "objectives and adventures"; f8 the completed ones by
/// name, each an `ObjectiveCompletion {0: when, a Unix time in milliseconds}`, OBSERVED: 171 and
/// 172 of them in the goldens' own players, each with its time).
pub const OBJECTIVES_COMPONENT: u64 = 0x23a;

/// The own player's tutorial steps (0x1FE, "tutorial progress"; f0 a bit per step, FACT
/// `FUN_1407b5f40`).
pub const TUTORIAL_COMPONENT: u64 = 0x1fe;

/// The footsteps component, its f0 the steps' kind (FACT, the polymorph's start writes it).
const FOOTSTEPS: u64 = 0xb8;
/// The steps' kind of a player out of a polymorph: 0xB8 f0's default, which the built player keeps
/// (FACT, the schema; the polymorph's end gives back what its start found).
const PLAYER_FOOTSTEPS: i64 = 1;

/// The steps of `profile`'s player: its polymorph's f8 and sounds, else [`PLAYER_FOOTSTEPS`] and
/// none, the schema's empty names.
fn footsteps(profile: &PlayerProfile) -> (i64, tables::StepSounds) {
    profile.form.as_ref().map_or_else(
        || (PLAYER_FOOTSTEPS, tables::StepSounds::default()),
        |form| (form.footsteps, form.sounds.clone()),
    )
}

/// 0xB8 f7 (`FootstepSounds`) with the names of `sounds` in f3, f4 and f5 alone: the client reads
/// them at each step, jump and landing (`tables::StepSounds`). Its loops (f0 to f2) stay empty, as
/// the client starts f2 only when the component starts and stops it only when it stops (FACT
/// `FUN_140274ea0`, `FUN_140275590`), which a form's start and end are not.
fn step_sounds(sounds: &tables::StepSounds) -> Val {
    let name = |name: &String| Val::Str(name.clone());
    let set = Obj::new()
        .with(3, name(&sounds.jump))
        .with(4, name(&sounds.land));
    Val::Obj(set.with(5, name(&sounds.steps)))
}

/// The objective that, done, lets a player use the recall (`ability_homeworld`): the item's
/// interaction requirements (0x1DE) are any of this personal objective done and a TRV mastery
/// (`MetaLevel`) of 5 (FACT, the install's prefab; the client checks them before it sends the
/// interaction, `FUN_1407354b0`). The official players of the goldens pass by their mastery
/// (OBSERVED). trvd runs no golden thread, its new-player guide, so its players hold this
/// objective done (ours): otherwise a new player's recall stays locked below mastery 5.
pub const RECALL_OBJECTIVE: &str = "golden_thread_adventureworld_apply_style";

/// When trvd's players count [`RECALL_OBJECTIVE`] done, a Unix time in milliseconds (ours:
/// 2026-10-26, so that a player's entity is the same at every build).
pub const RECALL_OBJECTIVE_DONE_MS: i64 = 1_792_972_800_000;

/// The objectives component of a player: [`RECALL_OBJECTIVE`] done, every other field at the
/// client's defaults.
fn objectives_body() -> Result<Body, BuildError> {
    let mut body = Body::new(OBJECTIVES_COMPONENT)?;
    body.set(
        8,
        Val::StrMap(vec![(
            RECALL_OBJECTIVE.to_owned(),
            Val::Obj(Obj::new().with(0, Val::I64(RECALL_OBJECTIVE_DONE_MS))),
        )]),
    )?;
    Ok(body)
}

/// The own player's Shadow Tower record (0x272; FACT, the tower window reads its f0).
pub const TOWER_COMPONENT: u64 = 0x272;

/// The Shadow Tower record of a player's floors `tower` (floor, difficulty, seconds): f0 holds
/// each as {0: its floor set, the floor less 1, 1: the difficulty, 3: the seconds}, f2 and f5 at
/// the client's defaults (FACT, `FUN_1407b0650` and `FUN_1407b06e0`; a time of 0 and up is a
/// clear, `FUN_1407b0b50`).
fn tower_body(tower: &[(usize, Difficulty, f32)]) -> Result<Body, BuildError> {
    let entry = |&(floor, difficulty, seconds): &(usize, Difficulty, f32)| {
        let set = i64::try_from(floor - 1).unwrap_or_default();
        let entry = Obj::new().with(0, Val::Int(set));
        let entry = entry.with(1, Val::Int(difficulty as i64));
        Val::Obj(entry.with(3, Val::F32(seconds)))
    };
    let mut body = Body::new(TOWER_COMPONENT)?;
    body.set(0, Val::List(tower.iter().map(entry).collect()))?;
    Ok(body)
}

/// The own entity `entity`'s update to its player's Shadow Tower floors `tower`, its 0x272 whole
/// as its spawn has it: sent after a floor's clear, so a Pinnacle's tower window shows it.
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn tower_update(
    entity: u64,
    tower: &[(usize, Difficulty, f32)],
) -> Result<libretrv_codec::RawMessage, BuildError> {
    let mut run = libretrv_entity::UpdateBuilder::new();
    run.push(&tower_body(tower)?);
    Ok(protocol::entity_update(entity, &[run.bytes()]))
}

/// The health component: `health` as the current health and `energy` as the current energy.
fn health_body(health: f64, energy: f32) -> Result<Body, BuildError> {
    let mut body = Body::new(0x02)?;
    body.set(22, Val::F64(health))?;
    body.set(5, Val::F32(energy))?;
    Ok(body)
}

/// The id of role `n` ([`PlayerBuilder::layout`]): `ids.embedded`'s, or past its end one made from
/// the entity id.
fn id_at(ids: &OwnIds, n: usize) -> i64 {
    match ids.embedded.get(n) {
        Some(id) => i64::try_from(*id).unwrap_or(i64::MAX),
        None => {
            let entity = i64::try_from(ids.entity).unwrap_or(i64::MAX);
            let past = i64::try_from(n - ids.embedded.len() + 1).unwrap_or(i64::MAX);
            entity.saturating_mul(256).saturating_add(past)
        }
    }
}

/// `sections` ENDs: a body with every field at the client's default.
fn ends(sections: usize) -> Vec<u8> {
    vec![0x1e; sections]
}

/// The transform: position, gravity, scale and facing.
fn transform(position: [f32; 3], yaw: f32, scale: f32) -> Result<Body, BuildError> {
    let mut body = Body::new(0x2e)?;
    body.set(0, Val::Floats(position.to_vec()))?
        .set(3, Val::F32(PLAYER_GRAVITY))?
        .set(4, Val::F32(scale))?
        .set(6, Val::Floats(protocol::yaw_quaternion(yaw).to_vec()))?;
    Ok(body)
}

/// The TRV mastery component.
pub const MASTERY: u64 = 0x1c4;

/// The Geode mastery component, of the TRV mastery's layout (FACT, the shared visitor
/// `0x1406f7000`; the schema's fields).
pub const GEODE_MASTERY: u64 = 0x360;

/// Battle Level, the PvP track, of the TRV mastery's layout (FACT, the shared visitor `0x1406f7000`
/// and `pvpmetamods` in its vtable; OBSERVED, other players' field 1 in 90 official views, 11
/// values).
pub const PVP_MASTERY: u64 = 0x2c2;

/// The TRV mastery (0x1C4) of `mastery`: field 0 the reward ids of every level reached, 1 and 2
/// the level, 3 the experience into it, 5 the experience in all. OBSERVED: every official own
/// entity of the five goldens of 2026-10 carried these five fields, field 1 equal to field 2,
/// field 0 as long as the install's rewards of the levels 1 to it and field 3 below what the
/// level takes (14 of 14); the others' view holds field 1 alone (245 of 245), as its flags say
/// (FACT, protocol-map components.md). That field 3 is the experience into the level is
/// INFERRED (`FUN_14035d3a0`), field 5's meaning UNKNOWN (trvd's total; the official one was it
/// in 8 of 14 and above it in the rest). The Geode mastery (`wire` [`GEODE_MASTERY`]) and Battle
/// Level ([`PVP_MASTERY`]) are built the same over their own tracks (INFERRED from the shared
/// layout).
fn mastery_component(wire: u64, mastery: &MasteryShown) -> Result<Body, BuildError> {
    let rewards = mastery
        .rewards
        .iter()
        .map(|id| Val::I64(i64::from_ne_bytes(id.to_ne_bytes())))
        .collect();
    let mut body = Body::new(wire)?;
    body.set(0, Val::List(rewards))?
        .set(1, Val::Int(i64::from(mastery.level)))?
        .set(2, Val::Int(i64::from(mastery.level)))?
        .set(3, Val::Int(i64::from(mastery.xp)))?
        .set(
            5,
            Val::Int(i64::try_from(mastery.total).unwrap_or(i64::MAX)),
        )?;
    Ok(body)
}

/// The class progression: the active class, every owned class and the active one at its level
/// (the start level without progress) with its experience into the level, the owned ones marked
/// owned in f4 (a trial's active class not: the HUD then adds `$ClassNameTrialSuffix`, FACT
/// `FUN_1406462e0`), the starter class chosen
/// (while it waits to be picked, f3 true and no class owned or levelled, the active one shown at
/// 0: OBSERVED, the tutorial's entry; FACT, the client opens its class picker then);
/// at the cap its Paragon levels (field 9, which the HUD shows there in place of the level) and
/// the experience into the next (field 10; FACT, `FUN_140645500`, `FUN_14035e840`;
/// `libretrv_world::progress`); each class's subclass, field 8 whole, -1 for none (FACT
/// `FUN_1406469c0`; OBSERVED, 18 entries in every own login of the goldens); the class list's
/// sort, f13, when not the default 0 (FACT `FUN_1406468e0`; OBSERVED `SetClassSortOption` 0 and 1
/// with no answer, na and aw).
fn class_progress(profile: &PlayerProfile) -> Result<Body, BuildError> {
    let mut levels = vec![Val::Int(0); CLASS_COUNT];
    let mut experience = vec![Val::Int(0); CLASS_COUNT];
    let mut owned = vec![Val::Int(0); CLASS_COUNT];
    let mut paragon = vec![Val::Int(0); CLASS_COUNT];
    let mut capped = vec![Val::Int(0); CLASS_COUNT];
    let active = (!profile.starter_pending).then_some(&profile.active_class);
    for class in profile.owned_classes.iter().chain(active) {
        if let Some(index) = usize::try_from(*class).ok().filter(|i| *i < CLASS_COUNT) {
            let progress = profile.progress_of(*class);
            levels[index] = Val::Int(i64::from(progress.level).max(START_LEVEL));
            if progress.level >= libretrv_world::progress::MAX_LEVEL {
                paragon[index] = Val::Int(i64::from(progress.paragon));
                capped[index] = Val::Int(i64::from(progress.xp));
            } else {
                experience[index] = Val::Int(i64::from(progress.xp));
            }
            if profile.owned_classes.contains(class) {
                owned[index] = Val::Int(1);
            }
        }
    }
    let mut body = Body::new(0x14)?;
    body.set(0, Val::List(levels))?;
    body.set(1, Val::List(experience))?;
    body.set(9, Val::List(paragon))?;
    body.set(10, Val::List(capped))?;
    body.set(2, Val::Int(profile.active_class))?;
    body.set(3, Val::Bool(profile.starter_pending))?;
    body.set(4, Val::List(owned))?;
    let subclass = |class: i64| {
        let sub = profile.subclass_of(class);
        Val::Int(if (0..CLASS_COUNT as i64).contains(&sub) {
            sub
        } else {
            -1
        })
    };
    body.set(
        8,
        Val::List((0..CLASS_COUNT as i64).map(subclass).collect()),
    )?;
    if profile.class_sort != 0 {
        body.set(13, Val::Int(profile.class_sort))?;
    }
    Ok(body)
}

/// The entity's own fields (type 0x00): an empty base section, then the player's section with the
/// name (field 2) and the social id (field 3, an int64 the client compares with friend lists, party
/// members and owner ids), the loot-all rarity (field 28, an enum, when not the default 0; FACT,
/// `SetMinLootAllRarity` writes it, `FUN_1408d0b30`), the privilege level (field 4, when not 0:
/// an admin's `account.privilege`; FACT, player-build.md section 1, 400 or more is staff), the
/// Patron level (field 26, owner only, when not 0; FACT `FUN_1403112b0`), the name colours held
/// and preferred (fields 25 and 29, when not at their defaults; `protocol::write_held_colours`);
/// every other field at the default.
fn entity_section(
    name: &str,
    social_id: i64,
    loot_all_rarity: i64,
    privilege: i64,
    patron: i64,
    flagged: i64,
    (colours, preferred): &(Vec<(i64, i64)>, i64),
) -> Vec<u8> {
    use libretrv_content::varint::{write_uleb, zigzag};
    let mut out = vec![0x1e];
    // Field 2, a string (binfab nibble 8): token (2 << 4) | 8.
    out.push(0x28);
    write_uleb(name.len() as u64, &mut out);
    out.extend_from_slice(name.as_bytes());
    // Field 3, eight bytes (nibble 6): token (3 << 4) | 6.
    out.push(0x36);
    out.extend_from_slice(&social_id.to_le_bytes());
    if privilege != 0 {
        // Field 4, the privilege level, a varint: token 4 << 4.
        write_uleb(4 << 4, &mut out);
        write_uleb(zigzag(privilege), &mut out);
    }
    if flagged != 0 {
        // Field 22, the flagged achievements, eight bytes: token (22 << 4) | 6.
        write_uleb((22 << 4) | 6, &mut out);
        out.extend_from_slice(&flagged.to_le_bytes());
    }
    protocol::write_held_colours(colours, false, &mut out);
    if patron != 0 {
        // Field 26, a varint: token 26 << 4.
        write_uleb(26 << 4, &mut out);
        write_uleb(zigzag(patron), &mut out);
    }
    if loot_all_rarity != 0 {
        // Field 28, a varint (nibble 0): token 28 << 4.
        write_uleb(28 << 4, &mut out);
        write_uleb(zigzag(loot_all_rarity), &mut out);
    }
    protocol::write_preferred_colour(*preferred, false, &mut out);
    out.push(0x1e);
    out
}

/// The blocks a new player holds: every prefab of [`STARTER_BLOCKS_DIR`] in the install, by its
/// path below `prefabs/`, in path order.
fn starter_blocks(install: &Install) -> Vec<String> {
    let mut paths: Vec<String> = install
        .entries_in_dir(&format!("prefabs/{STARTER_BLOCKS_DIR}"))
        .filter_map(|entry| Some(prefab_path(entry.path())?.to_owned()))
        .collect();
    paths.sort();
    paths
}

/// The path below `prefabs/`, without the extension, of the install's prefab file `file`.
fn prefab_path(file: &str) -> Option<&str> {
    file.strip_prefix("prefabs/")?.strip_suffix(".binfab")
}

/// The keys of an [`OWNED_KINDS`] source: every key of the collection table it names, each once,
/// sorted; else every prefab of its directory ([`prefabs_in`]).
fn owned_keys(install: &Install, source: &str) -> Vec<String> {
    if !source.ends_with(".binfab") {
        return prefabs_in(install, source);
    }
    let Ok(data) = install.read(&format!("prefabs/{source}")) else {
        tracing::warn!(
            source,
            "a collection table did not read; its kind lists nothing"
        );
        return Vec::new();
    };
    let groups = tables::collection_groups(&data).into_iter();
    let keys: BTreeSet<String> = groups.flat_map(|(_, keys)| keys).collect();
    keys.into_iter().filter(|key| !key.is_empty()).collect()
}

/// Every prefab in `dir` below `prefabs/` and its folders (the fish's are by liquid), by its path
/// below `prefabs/`, sorted.
fn prefabs_in(install: &Install, dir: &str) -> Vec<String> {
    let pattern = format!("prefabs/{dir}/**.binfab");
    let entries = install.entries(&pattern);
    let mut keys: Vec<String> = (entries.into_iter().flatten())
        .filter_map(|entry| Some(prefab_path(entry.path())?.to_owned()))
        .collect();
    keys.sort();
    keys
}

/// Every collectable of `kind` in the install: the prefabs of its directory whose 0x82 names its
/// prefabs' slot type, keyed by their path below `prefabs/`, sorted, each to bind the kind's bar
/// slot type (the directories also hold effects and helpers without it, OBSERVED,
/// docs/research/s7-action-content.md section 5).
fn collectables(install: &Install, kind: &CollectionKind) -> Vec<Equippable> {
    let dir = format!("prefabs/{}", kind.dir);
    let mut items: Vec<Equippable> = install
        .entries_in_dir(&dir)
        .filter_map(|entry| {
            let key = prefab_path(entry.path())?.to_owned();
            let data = install.read(entry.path()).ok()?;
            (slot_type(&data) == Some(kind.prefab_slot_type)).then_some(Equippable {
                path: key,
                slot_type: Some(kind.slot_type),
            })
        })
        .collect();
    items.sort_by(|a, b| a.path.cmp(&b.path));
    items
}

/// The slot type an item prefab names: its component 0x82's field 0 (FACT, player-build.md
/// section 2.4), when below [`SLOT_TYPES`].
fn slot_type(prefab: &[u8]) -> Option<usize> {
    let libretrv_content::binfab::Binfab::Entity { components, .. } =
        libretrv_content::binfab::parse(prefab)
    else {
        return None;
    };
    let item = components.iter().find(|c| c.kind == 0x82)?;
    let doc = item.parse();
    let value = doc.root()?.get(0)?.as_zigzag()?;
    usize::try_from(value).ok().filter(|t| *t < SLOT_TYPES)
}

/// Where a player holds its bar's items: the ability bar's filled slots by index, in slot order,
/// each item with its entity id.
struct Layout<'a> {
    bar: Vec<(usize, &'a Equippable, i64)>,
    /// The slots whose ability the level has not unlocked, and a cave explorer's locked ones
    /// ([`PlayerBuilder::explorer_locks`]).
    locked: BTreeSet<usize>,
}

impl Layout<'_> {
    /// The slot `index`'s item: its path, its id, whether it is locked and what `picks` has it
    /// play.
    fn held(
        &self,
        index: usize,
        picks: &BTreeMap<String, Pick>,
    ) -> Option<(String, i64, bool, Option<i64>)> {
        let (_, item, id) = self.bar.iter().find(|(slot, _, _)| *slot == index)?;
        let locked = self.locked.contains(&index);
        let pick = pick_of(item, picks).map(|pick| pick.slot);
        Some((item.path.clone(), *id, locked, pick))
    }
}

/// The container of `inventory` whose component is `wire`, when it holds one. An empty Escrow
/// (0xE2) stays at the client's default: the join pours it back first, and a trade's changes come
/// as deltas. One a full bag kept a stack in goes whole, so that the client's copy matches what the
/// pour back at a later post use takes out of it.
fn container_of(inventory: &Inventory, wire: u64) -> Option<&Container> {
    let kind = ContainerKind::ALL
        .into_iter()
        .find(|kind| protocol::container_wire(*kind) == wire)?;
    let container = inventory.container(kind)?;
    let empty = || container.slots().all(|slot| slot.is_none());
    (kind != ContainerKind::Escrow || !empty()).then_some(container)
}

/// A bar slot holding one of the item the client builds from `item`'s prefab with `id`, with the
/// official bar's overrides: the item component's field 22 [`BAR_ITEM_F22`], and for an ability
/// the level has not unlocked the item core's field 1, locked (OBSERVED, the level-1 trial:
/// `0x62 {22: 1}` on every slot, `0x68 {1: true}` on each locked ability). The
/// client draws a slot's lock from that field (FACT, the bar's `FUN_14033d4d0`, item core +0x108).
/// A picker playing another than its prefab's says so in its 0x144 (OBSERVED: 4 of 4 melee bars, no
/// bow bar), and an item whose use consumes charges holds the count it shows, `charges`, in its
/// 0x174 f0 (OBSERVED: the flask of every own entry; [`PlayerBuilder::with_charges`]). An emblem
/// in the flask's second slot says slot type 31 in its 0x82 f0, which its prefab gives as 30
/// (FACT `FUN_1407612e0`; OBSERVED in the reply to an `Equip` at index 1).
fn slot(
    item: &Equippable,
    id: i64,
    (locked, pick): (bool, Option<&Pick>),
    charges: Option<i64>,
    throw: Option<&FormThrow>,
) -> Result<Val, BuildError> {
    let mut overrides = vec![(0x62, item_field_22()?)];
    if locked {
        overrides.push((ITEM_CORE, item_lock(true)?));
    }
    if item.slot_type == Some(EMBLEM_SLOT_TYPES[1]) {
        let mut equip = Body::new(0x82)?;
        equip.set(0, Val::Int(EMBLEM_SLOT_TYPES[1] as i64))?;
        overrides.push((0x82, equip.encode()));
    }
    if let Some(pick) = pick.filter(|pick| pick.slot != pick.default) {
        overrides.push((tables::VARIANT_COMPONENT, item_pick(pick.slot)?));
    }
    if let Some(shown) = charges {
        overrides.push((tables::ITEM_CHARGES_COMPONENT, item_charges(shown)?));
    }
    // A conveyance form's throw: the row's, at the slot type it stands in for.
    if let Some((_, throw)) = throw.filter(|(path, _)| *path == tables::prefab_key(&item.path)) {
        overrides.push((tables::THROWER_USE, form_throw(throw)?));
        if let Some(slot_type) = item.slot_type.and_then(|t| i64::try_from(t).ok()) {
            let mut equip = Body::new(0x82)?;
            equip.set(0, Val::Int(slot_type))?;
            overrides.push((0x82, equip.encode()));
        }
    }
    Ok(Val::Obj(
        Obj::new()
            .with(0, Val::prefab_with(&item.path, id, overrides))
            .with(1, Val::Int(1)),
    ))
}

/// Which of the flask's emblem slots `kind` is, 0 or 1 ([`EMBLEM_SLOT_TYPES`]); `None` for
/// another kind.
fn emblem_slot(kind: &CollectionKind) -> Option<usize> {
    let emblem = kind.kind == EMBLEM_KIND;
    let slot = EMBLEM_SLOT_TYPES.iter().position(|t| *t == kind.slot_type);
    slot.filter(|_| emblem)
}

/// The item component (0x62) with field 22 [`BAR_ITEM_F22`] alone, as a bar item's override.
fn item_field_22() -> Result<Vec<u8>, BuildError> {
    let mut body = Body::new(0x62)?;
    body.set(22, Val::Int(BAR_ITEM_F22))?;
    Ok(body.encode())
}

/// A conveyance form's throw by key, with the fields its row gave it
/// ([`PlayerProfile::form_throw`]).
type FormThrow = (String, tables::Thrower);

/// A throw's 0x72 with the s1 fields a conveyance form's row gives it: f0 the bullet, f1 the
/// speed, f2 the gravity, f9 whether it consumes, f10 the slow, f11 the cost, f12 whether its
/// client predicts it and f16 the cooldown (FACT, the shared ctor `FUN_1407a8ba0`; the client reads
/// a bar item's overrides as its own, `FUN_140762660`).
fn form_throw(throw: &tables::Thrower) -> Result<Vec<u8>, BuildError> {
    let mut body = Body::new(tables::THROWER_USE)?;
    body.set_in(1, 0, Val::Str(throw.bullet.clone()))?
        .set_in(1, 1, Val::F32(throw.speed))?
        .set_in(1, 2, Val::F32(throw.gravity))?
        .set_in(1, 9, Val::Bool(throw.consumes))?
        .set_in(1, 10, Val::F32(throw.slow))?
        .set_in(1, 11, Val::F32(throw.cost))?
        .set_in(1, 12, Val::Bool(throw.predicted))?
        .set_in(1, 16, Val::F64(throw.cooldown))?;
    Ok(body.encode())
}

/// The item core (0x68) with field 1, the lock, alone: `locked` or not.
fn item_lock(locked: bool) -> Result<Vec<u8>, BuildError> {
    let mut body = Body::new(ITEM_CORE)?;
    body.set(1, Val::Bool(locked))?;
    Ok(body.encode())
}

/// The item charges (0x174) with f0, the count shown, alone.
fn item_charges(shown: i64) -> Result<Vec<u8>, BuildError> {
    let mut body = Body::new(tables::ITEM_CHARGES_COMPONENT)?;
    body.set(0, Val::Int(shown))?;
    Ok(body.encode())
}

/// What `picks` has the bar's `item` play, when it is a picker.
fn pick_of<'p>(item: &Equippable, picks: &'p BTreeMap<String, Pick>) -> Option<&'p Pick> {
    picks.get(&tables::prefab_key(&item.path))
}

/// A picker's 0x144 with s1.f0, what it plays, alone.
fn item_pick(plays: i64) -> Result<Vec<u8>, BuildError> {
    let mut body = Body::new(tables::VARIANT_COMPONENT)?;
    body.set_in(1, 0, Val::Int(plays))?;
    Ok(body.encode())
}

/// A bar slot's in-place change of the item it holds.
fn patched_slot(changes: Vec<(u64, Vec<u8>)>) -> Val {
    Val::Obj(Obj::new().with(0, Val::Patch { changes }))
}

/// The ability bar: `layout`'s items at their slots, each picker as `picks` has it, each item with
/// the count `charges` gives it, the rest of its [`BAR_SLOTS`] empty.
fn ability_bar(
    layout: &Layout<'_>,
    picks: &BTreeMap<String, Pick>,
    charges: impl Fn(&Equippable) -> Option<i64>,
    throw: Option<&FormThrow>,
) -> Result<Body, BuildError> {
    let mut slots: Vec<Val> = (0..BAR_SLOTS).map(|_| protocol::empty_slot()).collect();
    for (index, item, id) in &layout.bar {
        let locked = layout.locked.contains(index);
        let pick = pick_of(item, picks);
        slots[*index] = slot(item, *id, (locked, pick), charges(item), throw)?;
    }
    let mut body = Body::new(0x194)?;
    body.set(0, Val::List(slots))?;
    Ok(body)
}

/// The equipment of the player of `profile`: its [`bindings`], the chosen block (`placeable`) at
/// the Placeable slot type; all 53 flag words 0. No block is chosen until the player picks one:
/// the official own entity entered with slot type 9 at -1 (OBSERVED), and with a block bound at
/// entry the real client kept a placement cursor up outside build mode (INFERRED to be the
/// cause). The client only asks with `EquipItem`; the authority
/// writes the binding (FACT, `FUN_1407c13f0`, player-build.md section 2.5).
fn equipment(
    layout: &Layout<'_>,
    profile: &PlayerProfile,
    placeable: Option<i64>,
    face_hide: i64,
) -> Result<Body, BuildError> {
    let mut bindings = bindings(layout, profile);
    if let Some(slot) = placeable {
        bindings[PLACEABLE_SLOT_TYPE] = slot;
    }
    let mut body = Body::new(0x84)?;
    body.set(
        0,
        Val::List(bindings.iter().map(|b| Val::Int(*b)).collect()),
    )?;
    let mut hidden = vec![0; SLOT_TYPES];
    hidden[0] = profile.weapon_hidden;
    hidden[slot_type::FACE.unsigned_abs() as usize] = face_hide;
    let form = profile.form.iter().flat_map(Polymorph::slot_hides);
    for hide in form {
        if let Some(flags) = usize::try_from(hide.slot)
            .ok()
            .and_then(|t| hidden.get_mut(t))
        {
            *flags |= hide.reason;
        }
    }
    body.set(2, Val::List(hidden.into_iter().map(Val::Int).collect()))?;
    Ok(body)
}

/// The bindings of [`equipment`] without a chosen block: every slot type bound to the global slot
/// of the first item of the bar that names it, a conveyance form's throw first
/// ([`PlayerProfile::form_throw`], at BasicAbility: the left mouse button begins it in the
/// class's basic attack's stead), then the rest in slot order, then each of the class inventory's
/// slot types ([`CLASS_GEAR`]) to the active class's slot of it when that holds an item the
/// player did not unbind ([`PlayerProfile::unbound`]), as the official players' 0x84 bound them
/// to `700 + class × 6 + offset` (OBSERVED, docs/research/gear-inventory.md section 2.4); the
/// rest -1.
fn bindings(layout: &Layout<'_>, profile: &PlayerProfile) -> [i64; SLOT_TYPES] {
    let mut bindings = [-1i64; SLOT_TYPES];
    let form = profile.form_throw.as_ref().map(|(path, _)| path.as_str());
    let mut bar: Vec<_> = layout.bar.iter().collect();
    bar.sort_by_key(|(_, item, _)| Some(tables::prefab_key(&item.path).as_str()) != form);
    let bar = bar
        .into_iter()
        .filter_map(|(i, item, _)| Some((item.slot_type?, BAR_BASE + *i as i64)));
    let class = usize::try_from(profile.active_class).ok();
    let held = profile.inventory.container(ContainerKind::Class);
    let gear = CLASS_GEAR.iter().filter_map(|t| {
        if profile.unbound.contains(t) {
            return None;
        }
        let at = class_slot(class?, *t)?;
        held?.get(at)?;
        Some((
            usize::try_from(*t).ok()?,
            global_slot(ContainerKind::Class, at)?,
        ))
    });
    for (t, global) in bar.chain(gear) {
        if let Some(binding) = bindings.get_mut(t)
            && *binding == -1
        {
            *binding = global;
        }
    }
    bindings
}

/// The made-up body of class `stem` of [`PlayerBuilder::synthetic`], every name of it carrying
/// [`SYNTHETIC_MARK`] and the stem: a skeleton and an animation set, a level-1 skin of two parts
/// with the head at half scale, the basic ability at slot type 17 and a passive at 15, a starter
/// weapon at slot type 0 and a subclass passive at 34.
fn synthetic_class(stem: &str) -> ClassBody {
    let name = format!("{SYNTHETIC_MARK}_{stem}");
    let skeleton = format!("{name}_medium.skeleton.gr2");
    let skin = format!("{name}_lvl1");
    let part = |piece: &str, point: &str| SkinPart {
        model: format!("C_P_{name}_{piece}"),
        attach_point: point.to_owned(),
        extra: String::new(),
        scale: 1.0,
        flag: true,
        priorities: vec![(0, 2), (1, 2), (2, 3)],
    };
    let item = |path: &str, slot_type| Equippable {
        path: path.to_owned(),
        slot_type: Some(slot_type),
    };
    let basic = format!("abilities/{SYNTHETIC_MARK}/{stem}/basic");
    let passive = format!("abilities/{SYNTHETIC_MARK}/{stem}/passive");
    let weapon = format!("equipment/{SYNTHETIC_MARK}/starterweapon_{stem}");
    ClassBody {
        look: ClassLook {
            skeleton: skeleton.clone(),
            animation_set: format!("{name}_medium.gsf"),
            starter_items: vec![format!("{weapon}.prefab")],
            skins: [(1, skin.clone())].into(),
            abilities: [(1, vec![basic.clone(), passive.clone()])].into(),
            removed: BTreeMap::new(),
        },
        skins: [(
            skin,
            Skin {
                skeleton,
                parts: vec![part("torso", "AP_chest"), part("L_hand", "AP_l_hand")],
                head_scale: Some(0.5),
                creatures: vec![SkinBody {
                    skeleton: format!("{name}_flower.skeleton.gr2"),
                    parts: vec![part("flower_bot", "AP_bot"), part("flower_top", "AP_top")],
                    ..SkinBody::default()
                }],
                ..Skin::default()
            },
        )]
        .into(),
        abilities: vec![(1, item(&basic, 17)), (1, item(&passive, 15))],
        weapon: Some(item(&weapon, 0)),
        subclass_item: Some(item(
            &format!("abilities/{SYNTHETIC_MARK}/{stem}/subclass"),
            34,
        )),
    }
}

/// The look of gear of [`PlayerBuilder::synthetic`]: every class names a melee weapon's part at
/// `AP_r_prop` with its effects there, a hat's and a face's, as the knight's file does; each
/// class's starter weapon has a made-up blueprint of its own; one melee style,
/// `<SYNTHETIC_MARK>_blade.blueprint`. Its costumes are [`synthetic_costumes`].
fn synthetic_looks() -> GearLooks {
    let entries = CLASS_NUMBERS
        .iter()
        .map(|(number, _)| {
            let entry = |point: &str, item_type| tables::AttachPoint {
                part: point.to_owned(),
                effects: point.to_owned(),
                item_type,
                part_mode: 0,
            };
            (
                *number,
                vec![
                    entry("AP_r_prop", tables::item_type::WEAPON_MELEE),
                    entry("AP_hat", tables::item_type::HAT),
                    entry("AP_face", tables::item_type::FACE),
                ],
            )
        })
        .collect();
    let items = CLASS_NUMBERS
        .iter()
        .map(|(_, stem)| {
            (
                format!("equipment/{SYNTHETIC_MARK}/starterweapon_{stem}"),
                look::ItemLook {
                    blueprint: format!("{SYNTHETIC_MARK}_{stem}_weapon.blueprint"),
                    name_key: format!("${SYNTHETIC_MARK}_{stem}_weapon"),
                    description_key: String::new(),
                    item_type: tables::item_type::WEAPON_MELEE,
                    effects: String::new(),
                },
            )
        })
        .collect();
    let blade = format!("{SYNTHETIC_MARK}_blade.blueprint");
    let style = look::Style {
        appearance: tables::Appearance {
            name_key: format!("${blade}"),
            description_key: String::new(),
            appearance_type: tables::appearance_type::WEAPON_MELEE,
            tags: Vec::new(),
            prefab: String::new(),
            blueprint: blade,
        },
        item_type: tables::item_type::WEAPON_MELEE,
        group: String::new(),
    };
    GearLooks::from_parts(entries, items, vec![style])
}

/// The costumes of [`PlayerBuilder::synthetic`]: for every class one costume,
/// `<SYNTHETIC_MARK>_<stem>_costume`, its level skin's parts under made-up models of their own
/// and a made-up particle mapping; no secondary skin, no class mappings.
fn synthetic_costumes() -> Costumes {
    let skins = CLASS_NUMBERS
        .iter()
        .map(|(number, stem)| {
            let body = synthetic_class(stem);
            let mut skin = body.skins.values().next().cloned().unwrap_or_default();
            for part in &mut skin.parts {
                part.model = format!("{}_costume", part.model);
            }
            skin.effects.particles = vec![ParticleMapping {
                name: format!("$VFX_{SYNTHETIC_MARK}_COSTUME"),
                effect: format!("{SYNTHETIC_MARK}_{stem}_costume.pkfx"),
                colors: None,
            }];
            skin.class = Some(*number);
            (format!("{SYNTHETIC_MARK}_{stem}_costume"), skin)
        })
        .collect();
    Costumes::from_parts(skins, BTreeMap::new(), BTreeMap::new())
}

/// Synthetic class bodies and builders for the tests of other modules: made-up values only, no
/// install.
#[cfg(test)]
pub(crate) mod testing {
    use libretrv_content::tables::SkinPart;

    use super::*;

    /// A made-up class body: the medium skeleton and animation set of a class named `zq`, a skin
    /// of two parts with the head at half scale, two abilities (slot types 17 and 15) and a
    /// starter weapon (slot type 0).
    pub(crate) fn knight() -> ClassBody {
        let part = |model: &str, point: &str| SkinPart {
            model: model.into(),
            attach_point: point.into(),
            extra: String::new(),
            scale: 1.0,
            flag: true,
            priorities: vec![(0, 2), (1, 2), (2, 3)],
        };
        ClassBody {
            look: ClassLook {
                skeleton: "zq_medium.skeleton.gr2".into(),
                animation_set: "zq_medium.gsf".into(),
                starter_items: vec!["equipment/starterweapon_zq.prefab".into()],
                skins: [(1, "zq_lvl1".to_owned())].into(),
                abilities: [(1, vec!["abilities/zq/basic".to_owned()])].into(),
                removed: BTreeMap::new(),
            },
            skins: [(
                "zq_lvl1".to_owned(),
                Skin {
                    skeleton: "zq_medium.skeleton.gr2".into(),
                    parts: vec![
                        part("C_P_zq_torso", "AP_chest"),
                        part("C_P_zq_L_hand", "AP_l_hand"),
                    ],
                    head_scale: Some(0.5),
                    ..Skin::default()
                },
            )]
            .into(),
            abilities: vec![
                (1, item("abilities/zq/basic", Some(17))),
                (1, item("abilities/zq/passive", Some(15))),
            ],
            weapon: Some(item("equipment/starterweapon_zq", Some(0))),
            subclass_item: None,
        }
    }

    /// The [`knight`] body as class `class` has it: the knight's own abilities for class 0, for
    /// another class abilities of its own, their paths ending in its number, so that a switch
    /// replaces them.
    pub(crate) fn knight_of(class: i64) -> ClassBody {
        let mut body = knight();
        if class != 0 {
            for (_, item) in &mut body.abilities {
                item.path = format!("{}_{class}", item.path);
            }
            for paths in body.look.abilities.values_mut() {
                for path in paths {
                    *path = format!("{path}_{class}");
                }
            }
        }
        body
    }

    pub(crate) fn item(path: &str, slot_type: Option<usize>) -> Equippable {
        Equippable {
            path: path.into(),
            slot_type,
        }
    }

    /// A builder of the [`knight_of`] body for each class of `classes` (wire numbers), with dodge,
    /// jump and the block tool as the generic abilities, two blocks and trvd's base stats.
    pub(crate) fn builder_of(classes: &[i64]) -> PlayerBuilder {
        PlayerBuilder::from_parts(
            classes
                .iter()
                .map(|class| (*class, knight_of(*class)))
                .collect(),
            vec![
                item("ability_dodge", Some(20)),
                item("abilities/jump/multi", Some(40)),
                item("ability_delete_block", Some(10)),
            ],
            vec![
                item("placeable/block/textured/stone_01", Some(9)),
                item("placeable/block/color/blue_01", Some(9)),
            ],
            BaseStats::of(libretrv_world::data::Data::builtin()),
        )
    }

    /// The builder of the knight (class 0) alone.
    pub(crate) fn builder() -> PlayerBuilder {
        builder_of(&[0])
    }
}

#[cfg(test)]
mod tests {
    use libretrv_content::binfab::{self, Value};
    use libretrv_entity::{ComponentView, EntityView, FieldDef, PRIVATE_SLOTS, Schema};

    use super::testing::*;
    use super::*;
    use libretrv_world::Progress;
    use libretrv_world::data::Data;

    #[test]
    fn the_own_section_carries_a_privilege_only_when_one_is_set() {
        let field_4 = |privilege| {
            let body = entity_section("Zq", 7, 0, privilege, 0, 0, &(Vec::new(), -1));
            let doc = binfab::parse_sections(&body);
            doc.sections
                .get(1)
                .and_then(|section| section.get(4))
                .and_then(Value::as_zigzag)
        };
        assert_eq!(field_4(400), Some(400));
        assert_eq!(field_4(0), None, "a player's comes from the entry's event");
    }

    /// The components the others' view of a built player holds less of than its own entity: the
    /// private containers trvd fills (the twelve but the auction's), the quick slots, the
    /// crafting skills, the cornerstone slots, the class progression, the objectives, the
    /// collections, the flask's emblems and the health, in the entity's order.
    const OWNER_ONLY: [u64; 19] = [
        0x192, 0x120, 0x5e, 0x7a, 0x96, 0x14, 0x23a, 0xf2, 0xf4, 0xf6, 0xf8, 0x390, 0x82e, 0x2aa,
        0x1bc, 0x150, 0x22e, 0x2d8, 0x02,
    ];

    /// [`OWNER_ONLY`] for a builder without collectables, whose 0x1BC stays at the defaults.
    fn owner_only_without_collections() -> Vec<u64> {
        OWNER_ONLY.into_iter().filter(|w| *w != 0x1bc).collect()
    }

    /// What a new player of `players` holds, under ids from 9,000.
    fn starters(players: &PlayerBuilder) -> Inventory {
        players.starter_inventory(&EntityIds::new(9_000))
    }

    /// The prefab path and id of a slot's item, when it holds one.
    fn held(slot: &Val) -> Option<(String, i64)> {
        match slot {
            Val::Obj(obj) => match obj.get(0, 0) {
                Some(Val::Prefab { path, id, .. }) => Some((path.clone(), *id)),
                _ => None,
            },
            _ => None,
        }
    }

    /// The slots of container `wire` in `entity`.
    fn slots_of(entity: &EntityView<'_>, wire: u64) -> Vec<Val> {
        match entity.component(wire).and_then(|c| c.get(0, 0)) {
            Some(Val::List(slots)) => slots,
            other => panic!("{wire:#x}: {other:?}"),
        }
    }

    fn component<'e>(entity: &'e binfab::Entity<&[u8]>, wire: u64) -> binfab::Document<'e> {
        let doc = binfab::parse_sections(entity.component(wire).expect("component"));
        assert!(doc.is_complete(), "{wire:#x}");
        doc
    }

    /// What reading `blob`, an entity trvd built, against the schema finds that does not fit: a
    /// value of another type than its field's, a container under another element tag than the
    /// client's reader takes (libretrv-entity's `Note::Mistyped`), a part no value holds. Empty for
    /// every entity the builders write: none writes an empty array of an element type the schema
    /// does not know, which the builder refuses (`BuildError::UnknownElement`), and every container
    /// carries the tag its element type travels in.
    fn misfits(blob: &[u8]) -> Vec<(u64, libretrv_entity::Note)> {
        let entity = EntityView::parse(blob).expect("the entity parses");
        entity
            .components()
            .iter()
            .flat_map(|c| c.notes().iter().map(move |note| (c.wire(), note.clone())))
            .filter(|(_, note)| {
                matches!(
                    note,
                    libretrv_entity::Note::Mistyped { .. }
                        | libretrv_entity::Note::Unreadable { .. }
                )
            })
            .collect()
    }

    /// The user's install (`TRV_INSTALL`, else `<workspace>/Trove/Games/Trove/Live`), if there.
    fn install() -> Option<Install> {
        let root = std::env::var_os("TRV_INSTALL").map_or_else(
            || {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .ancestors()
                    .nth(2)
                    .map(|workspace| workspace.join("Trove/Games/Trove/Live"))
            },
            |root| Some(std::path::PathBuf::from(root)),
        )?;
        if !root.join("manifest.txt").is_file() {
            eprintln!("no TRV install at {}: skipped", root.display());
            return None;
        }
        Some(Install::open(root).expect("the install opens"))
    }

    #[test]
    fn the_others_build_the_same_entity_from_what_they_are_shown() {
        let players = PlayerBuilder::synthetic();
        let inventory = starters(&players);
        // The block inventory holds the starter blocks, and its slots are the owner's alone.
        let blocks = inventory.container(ContainerKind::Build).unwrap();
        assert!(!ContainerKind::Build.shown_to_others() && blocks.slots().any(|s| s.is_some()));
        let ids = OwnIds {
            entity: 9,
            embedded: (100..100 + players.max_embedded() as u64).collect(),
        };
        let profile = |inventory| PlayerProfile::new("Zq", 6, [0.0; 3]).with_inventory(inventory);
        let (whole, seen) = (
            profile(inventory.clone()),
            profile(inventory.seen_by_others()),
        );
        assert_eq!(
            players.others_entity(&whole, &ids, 7).unwrap(),
            players.others_entity(&seen, &ids, 7).unwrap()
        );
        assert_eq!(players.look(&whole), players.look(&seen));
    }

    #[test]
    fn every_class_builds_from_the_install() {
        let Some(install) = install() else { return };
        let players = PlayerBuilder::load(&install, BaseStats::of(Data::builtin())).expect("loads");
        // The starter blocks are the install's whole Primal set, placeable blocks, in path order.
        let blocks: Vec<(String, u32)> = players
            .starter_items(None)
            .into_iter()
            .filter(|(kind, _, _)| *kind == ContainerKind::Build)
            .map(|(_, _, stack)| (stack.prefab, stack.count))
            .collect();
        let primal: Vec<(String, u32)> = SYNTHETIC_PRIMAL
            .iter()
            .map(|colour| {
                (
                    format!("{STARTER_BLOCKS_DIR}/{colour}"),
                    STARTER_BLOCK_COUNT,
                )
            })
            .collect();
        assert_eq!(blocks, primal);
        assert!(
            players
                .blocks
                .iter()
                .all(|block| block.slot_type == Some(PLACEABLE_SLOT_TYPE))
        );
        // What every player owns: the unlocks' defaults the builder has (FACT 103-457: 73 rows,
        // the Destral bow's twice and `crimefigter_lvl1` misspelt, so 71), and the stand-ins, the
        // default mount, magrider and pole, each resolved; of the 1,000 and more styles, only
        // those.
        assert!(players.looks().styles().count() > 1_000);
        let defaults: usize = players.defaults.values().map(BTreeSet::len).sum();
        assert_eq!((defaults, players.stand_ins.len()), (71, 3));
        assert!(players.is_stand_in(2, DEFAULT_MOUNT) && players.is_stand_in(5, DEFAULT_MAGRIDER));
        assert!(players.is_stand_in(11, default_pole()));
        let new = PlayerProfile::new("Zq", 0, [0.0; 3]);
        let styles = players.looks().styles();
        let owned = styles
            .filter(|style| players.owns(&new, 0, style.name()))
            .count();
        assert_eq!(owned, players.defaults[&0].len());
        for (number, stem) in CLASS_NUMBERS {
            let profile = PlayerProfile::new("Zq", number, [63.5, 91.0, 64.5])
                .with_inventory(starters(&players));
            let ids = OwnIds {
                entity: 9,
                embedded: Vec::new(),
            };
            let blob = players
                .own(&profile, &ids, 7)
                .unwrap_or_else(|e| panic!("{stem}: {e}"));
            // A costume of its class builds into the entity too, its parts on the rig.
            if let Some(costume) = players
                .costumes()
                .skin_names()
                .find(|name| {
                    players.costumes().skin(name).is_some_and(|skin| {
                        skin.class == Some(number) && !skin.level_skin && !skin.parts.is_empty()
                    })
                })
                .map(str::to_owned)
            {
                let mut dressed = profile.clone();
                dressed.costumes.insert(number, costume.clone());
                let blob = players
                    .own(&dressed, &ids, 7)
                    .unwrap_or_else(|e| panic!("{stem}: {e}"));
                assert_eq!(misfits(&blob), [], "{stem}");
                let look = players.look(&dressed).expect(stem);
                let skin = players.costumes().skin(&costume).unwrap();
                assert!(
                    skin.parts.iter().all(|part| look
                        .parts
                        .values()
                        .any(|shown| shown.blueprint == part.model)),
                    "{stem}"
                );
            }
            // Its starter weapon hangs at its class's points with a model, before the skin.
            let look = players.look(&profile).expect(stem);
            let points = players.looks().points(number);
            let weapon: Vec<&super::super::look::Part> = look
                .parts
                .values()
                .filter(|part| !part.blueprint.is_empty() && points.contains(&part.point))
                .collect();
            assert!(!weapon.is_empty(), "{stem}: no weapon part");
            // The client's rules: alive, level, body, animation (libretrv_entity::rules).
            assert_eq!(
                libretrv_entity::rules::check_own_player(&blob),
                [],
                "{stem}"
            );
            assert_eq!(misfits(&blob), [], "{stem}");
            let entity = binfab::parse_entity(&blob).expect(stem);
            let rig = component(&entity, 0x50);
            let root = rig.root().unwrap();
            assert!(
                root.str(0).is_some_and(|s| s.ends_with(".skeleton.gr2")),
                "{stem}"
            );
            let Some(Value::Map { entries, .. }) = root.get(1) else {
                panic!("{stem}: no parts");
            };
            assert!(!entries.is_empty(), "{stem}");
            let attachments = component(&entity, 0x178);
            assert!(
                matches!(attachments.root().unwrap().get(2), Some(Value::Fixed32(_))),
                "{stem}: no head scale"
            );
            let animation = component(&entity, 0x52);
            assert!(
                animation
                    .root()
                    .unwrap()
                    .str(0)
                    .is_some_and(|s| s.ends_with(".gsf")),
                "{stem}"
            );
        }
    }

    #[test]
    fn the_synthetic_builder_keeps_the_clients_rules_in_every_class() {
        // No install: every class of the exe's enum from a made-up body, and the player keeps
        // the client's rules in each (trvd's test harness builds its
        // players with it).
        let players = PlayerBuilder::synthetic();
        assert_eq!(players.classes.len(), CLASS_NUMBERS.len());
        // Per player's bar: the class's two abilities, the six generic abilities, the chosen
        // mount, magrider and wings, two launchers and the subclass's passive. The items it holds
        // have libretrv-world's ids.
        assert_eq!(
            players.max_embedded(),
            2 + GENERIC_ABILITIES.len() + COLLECTION_KINDS.len() + MOST_LAUNCHERS + 1
        );
        let contains = |haystack: &[u8], needle: &str| {
            haystack
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        };
        for (number, stem) in CLASS_NUMBERS {
            let profile = PlayerProfile::new("Zq", number, [63.5, 85.0, 64.5])
                .with_owned([0])
                .with_inventory(starters(&players));
            let ids = OwnIds {
                entity: 9,
                embedded: (100..100 + players.max_embedded() as u64).collect(),
            };
            let blob = players.own(&profile, &ids, 7).unwrap();
            assert_eq!(
                libretrv_entity::rules::check_own_player(&blob),
                [],
                "{stem}"
            );
            assert_eq!(misfits(&blob), [], "{stem}");
            assert!(contains(&blob, SYNTHETIC_MARK), "{stem}");
            assert!(contains(&blob, stem), "{stem}");
            let own = EntityView::parse(&blob).unwrap_or_else(|e| panic!("{stem}: {e}"));
            let wires: Vec<u64> = OWN_COMPONENTS.iter().map(|(w, _)| *w).collect();
            assert_eq!(own.wires().collect::<Vec<_>>(), wires, "{stem}");
            // The bar: the class's basic ability first, bound at slot type 17, and the jump at
            // 40; the class inventory holds every class's weapon, each at its class's weapon
            // slot, and the class's is bound; the block inventory holds every block.
            let Some(Val::List(bindings)) = own.component(0x84).unwrap().get(0, 0) else {
                panic!("{stem}: the bindings");
            };
            assert_eq!(bindings[17], Val::Int(BAR_BASE), "{stem}");
            assert_eq!(bindings[40], Val::Int(BAR_BASE + 3), "{stem}");
            assert_eq!(bindings[0], Val::Int(700 + number * 6 + 3), "{stem}");
            let gear = slots_of(&own, 0x1c0);
            assert_eq!(gear.len(), 108, "{stem}");
            let weapon = usize::try_from(number * 6 + 3).unwrap();
            assert_eq!(
                held(&gear[weapon]).map(|(path, _)| path),
                Some(format!("equipment/{SYNTHETIC_MARK}/starterweapon_{stem}"))
            );
            assert_eq!(
                gear.iter().filter(|slot| held(slot).is_some()).count(),
                CLASS_NUMBERS.len(),
                "{stem}"
            );
            let Some(Val::List(slots)) = own.component(0x194).unwrap().get(0, 0) else {
                panic!("{stem}: the bar");
            };
            let prefab = |slot: &Val| match slot {
                Val::Obj(obj) => match obj.get(0, 0) {
                    Some(Val::Prefab { path, .. }) => Some(path.clone()),
                    _ => None,
                },
                _ => None,
            };
            assert_eq!(
                prefab(&slots[0]),
                Some(format!("abilities/{SYNTHETIC_MARK}/{stem}/basic"))
            );
            assert_eq!(prefab(&slots[3]).as_deref(), Some("abilities/jump/multi"));
            // The bar as the puppets read it: the same paths, with the ids the slots hold. After
            // the generic abilities, a slot per kind: the defaults, the mount, magrider and
            // flask, bound by their slot types; the other kinds empty, theirs unbound.
            let bar = players.bar(number, &ids);
            let first = 2 + GENERIC_ABILITIES.len();
            let mut shown = 0;
            for (offset, kind) in COLLECTION_KINDS.iter().enumerate() {
                let default = format!("{}/{SYNTHETIC_MARK}_1", kind.dir);
                let at = first + offset;
                if players.is_default(kind.kind, &default) {
                    shown += 1;
                    assert_eq!(prefab(&slots[at]), Some(default), "{stem}");
                    let global = BAR_BASE + i64::try_from(at).unwrap();
                    assert_eq!(bindings[kind.slot_type], Val::Int(global), "{stem}");
                } else {
                    assert_eq!(prefab(&slots[at]), None, "{stem}");
                    assert_eq!(bindings[kind.slot_type], Val::Int(-1), "{stem}");
                }
            }
            assert_eq!(shown, 3, "{stem}");
            assert_eq!(bar.len(), 2 + GENERIC_ABILITIES.len() + shown, "{stem}");
            assert_eq!(
                bar[0],
                (format!("abilities/{SYNTHETIC_MARK}/{stem}/basic"), 100)
            );
            assert_eq!(bar[3], ("abilities/jump/multi".to_owned(), 103));
            let filled: Vec<String> = slots.iter().filter_map(prefab).collect();
            let paths: Vec<String> = bar.iter().map(|(path, _)| path.clone()).collect();
            assert_eq!(filled, paths, "{stem}");
            let blocks = slots_of(&own, 0x192);
            assert_eq!(blocks.len(), 55, "{stem}");
            assert_eq!(
                blocks.iter().filter(|slot| held(slot).is_some()).count(),
                SYNTHETIC_PRIMAL.len() + PLACEHOLDER_BLOCKS.len() + PLACEHOLDER_OBJECTS.len(),
                "{stem}"
            );
            // The others' entity reads whole, and a switch to the class builds.
            let others = players.others_entity(&profile, &ids, 7).unwrap();
            let others = EntityView::parse(&others).unwrap_or_else(|e| panic!("{stem}: {e}"));
            assert_eq!(differing(&own, &others), OWNER_ONLY, "{stem}");
            for (wire, body) in players.class_switch(&profile, &ids).unwrap() {
                assert!(
                    binfab::parse_sections(&body).is_complete(),
                    "{stem} {wire:#x}"
                );
            }
        }
    }

    #[test]
    fn a_built_player_has_every_component_in_order() {
        let profile = PlayerProfile::new("Zq Player", 0, [63.5, 91.0, 64.5]).facing(1.0);
        let ids = OwnIds {
            entity: 77,
            embedded: Vec::new(),
        };
        let blob = builder().own(&profile, &ids, 7).unwrap();
        let entity = binfab::parse_entity(&blob).unwrap();
        assert_eq!((entity.kind, entity.id), (PLAYER_KIND, 77));
        let wires: Vec<u64> = entity.components.iter().map(|(w, _)| *w).collect();
        let expected: Vec<u64> = OWN_COMPONENTS.iter().map(|(w, _)| *w).collect();
        assert_eq!(wires, expected);
        // Every component parses whole and has its sections.
        for (wire, sections) in OWN_COMPONENTS {
            let doc = component(&entity, wire);
            assert_eq!(doc.sections.len(), sections, "{wire:#x}");
        }
        assert_eq!(libretrv_entity::rules::check_own_player(&blob), []);
        // Nothing of a captured profile: the head holds its class (f7, the knight's 0) alone.
        assert_eq!(entity.component(0xdc), Some(&[0x70, 0x00, 0x1e][..]));
    }

    #[test]
    fn abilities_are_bound_and_the_weapon_equipped() {
        let players = builder();
        let profile =
            PlayerProfile::new("Zq", 0, [0.0, 0.0, 0.0]).with_inventory(starters(&players));
        let ids = OwnIds {
            entity: 5,
            embedded: vec![300, 301, 302, 303, 304],
        };
        let blob = players.own(&profile, &ids, 7).unwrap();
        let entity = binfab::parse_entity(&blob).unwrap();
        // The bar: the class's two abilities, then dodge, jump and the block tool, each built
        // by the client from its prefab with a fresh id; 60 slots.
        let bar = component(&entity, 0x194);
        let slots = bar.root().unwrap().items(0).unwrap();
        assert_eq!(slots.len(), BAR_SLOTS);
        let pointer = |slot: &Value<'_>| match slot {
            Value::Object(o) => match o.get(0) {
                Some(Value::Pointer(binfab::Pointer::Other(payload))) => Some(payload.to_vec()),
                _ => None,
            },
            _ => None,
        };
        let jump = pointer(&slots[3]).unwrap();
        assert_eq!(&jump[2..22], b"abilities/jump/multi");
        // The fourth fresh id, 303: zigzag 606; then the item component's field 22, 1, as on
        // every official bar item.
        assert_eq!(jump[22..], [0xde, 0x04, 0x62, 0x04, 0xe0, 0x02, 0x02, 0x1e]);
        assert!(pointer(&slots[5]).is_none());
        // The bindings: basic 17 -> bar 0, passive 15 -> 1, dodge 20 -> 2, jump 40 -> 3, block
        // tool 10 -> 4, weapon 0 -> the knight's weapon slot of the class inventory, 3; the rest
        // -1.
        let equipment = component(&entity, 0x84);
        let bindings: Vec<i64> = equipment
            .root()
            .unwrap()
            .items(0)
            .unwrap()
            .iter()
            .map(|v| v.as_zigzag().unwrap())
            .collect();
        assert_eq!(bindings.len(), SLOT_TYPES);
        let bound: Vec<(usize, i64)> = bindings
            .iter()
            .enumerate()
            .filter(|(_, b)| **b != -1)
            .map(|(t, b)| (t, *b))
            .collect();
        assert_eq!(
            bound,
            [
                (0, 703),
                (10, 404),
                (15, 401),
                (17, 400),
                (20, 402),
                (40, 403)
            ]
        );
        // The blocks: two stacks in the build bag's 55 slots; choosing the second binds it
        // at the Placeable slot type, and without a choice nothing is bound there.
        let view = EntityView::parse(&blob).unwrap();
        let blocks = slots_of(&view, 0x192);
        assert_eq!(blocks.len(), 55);
        assert_eq!(
            blocks.iter().filter_map(held).collect::<Vec<_>>(),
            [
                ("placeable/block/textured/stone_01".to_owned(), 9_001),
                ("placeable/block/color/blue_01".to_owned(), 9_002),
            ]
        );
        let placed = |placeable| {
            let body = players.equipment_body(&profile, placeable).unwrap();
            let doc = binfab::parse_sections(&body);
            doc.root().unwrap().items(0).unwrap()[PLACEABLE_SLOT_TYPE].as_zigzag()
        };
        assert_eq!((placed(Some(201)), placed(None)), (Some(201), Some(-1)));
        // The class inventory: its 108 slots, the knight's weapon at its weapon slot with the id
        // libretrv-world gave it.
        let gear = slots_of(&view, 0x1c0);
        assert_eq!(gear.len(), 108);
        assert_eq!(
            held(&gear[3]),
            Some(("equipment/starterweapon_zq".to_owned(), 9_000))
        );
        assert_eq!(gear.iter().filter(|slot| held(slot).is_some()).count(), 1);
        // The entity's own fields: two sections, the name and the social id.
        let own = binfab::parse_sections(entity.component(0x00).unwrap());
        assert!(own.is_complete());
        assert_eq!(own.sections.len(), 2);
        assert_eq!(own.sections[1].str(2), Some("Zq"));
        assert_eq!(own.sections[1].get(3), Some(&Value::Fixed64(7)));
    }

    #[test]
    fn a_new_player_holds_its_starter_class_weapon_and_the_blocks() {
        // The starter class's weapon at its class's weapon slot, class × 6 + 3 (FACT,
        // FUN_1406492a0), and the blocks in the build bag, a stack each.
        let players = builder_of(&[0, 6]);
        let stack = |path: &str, count| ItemStack::new(path, count);
        let weapon = |at| {
            (
                ContainerKind::Class,
                at,
                stack("equipment/starterweapon_zq", 1),
            )
        };
        let blocks = [
            (
                ContainerKind::Build,
                0,
                stack("placeable/block/textured/stone_01", STARTER_BLOCK_COUNT),
            ),
            (
                ContainerKind::Build,
                1,
                stack("placeable/block/color/blue_01", STARTER_BLOCK_COUNT),
            ),
        ];
        let [stone, blue] = blocks.clone();
        assert_eq!(players.starter_items(Some(6)), [weapon(39), stone, blue]);
        assert_eq!(players.starter_weapon(0), Some(weapon(3)));
        // Without a starter class every class is available, and each holds its weapon.
        let [stone, blue] = blocks;
        assert_eq!(
            players.starter_items(None),
            [weapon(3), weapon(39), stone, blue]
        );
        // The synthetic builder: all 18 classes' weapons, the Primal set and the placeholder's
        // placeables, each placed.
        let players = PlayerBuilder::synthetic();
        let held = starters(&players);
        let placeables = PLACEHOLDER_BLOCKS.len() + PLACEHOLDER_OBJECTS.len();
        assert_eq!(
            held.items().count(),
            CLASS_NUMBERS.len() + SYNTHETIC_PRIMAL.len() + placeables
        );
        for (number, stem) in CLASS_NUMBERS {
            let at = usize::try_from(number * 6 + 3).unwrap();
            let slot = held.container(ContainerKind::Class).unwrap().get(at);
            assert_eq!(
                slot.map(|slot| slot.item.prefab.as_str()),
                Some(format!("equipment/{SYNTHETIC_MARK}/starterweapon_{stem}").as_str())
            );
        }
    }

    #[test]
    fn a_class_switch_rebinds_the_gear_and_keeps_every_held_item() {
        // Every class's gear is held at once: a switch leaves the containers alone (no 0x1C0 in
        // it), keeps every item's id, and binds the new class's weapon slot.
        let players = builder_of(&[0, 6]);
        let inventory = starters(&players);
        let ids = OwnIds {
            entity: 5,
            embedded: (300..300 + players.max_embedded() as u64).collect(),
        };
        let knight = PlayerProfile::new("Zq", 0, [0.0; 3])
            .with_owned([6])
            .with_inventory(inventory.clone());
        let mut icemage = knight.clone();
        icemage.active_class = 6;
        let switched = players.class_switch(&icemage, &ids).unwrap();
        assert!(switched.iter().all(|(wire, _)| *wire != 0x1c0));
        let (_, equipment) = switched.iter().find(|(wire, _)| *wire == 0x84).unwrap();
        let bindings = ComponentView::parse(0x84, equipment).unwrap();
        let Some(Val::List(bound)) = bindings.get(0, 0) else {
            panic!("the bindings");
        };
        assert_eq!(bound[0], Val::Int(739));
        // The own entity before and after holds the same containers, byte for byte.
        let before = players.own(&knight, &ids, 7).unwrap();
        let after = players.own(&icemage, &ids, 7).unwrap();
        let (before, after) = (
            EntityView::parse(&before).unwrap(),
            EntityView::parse(&after).unwrap(),
        );
        for kind in ContainerKind::ALL {
            let wire = protocol::container_wire(kind);
            if kind != ContainerKind::Bar {
                assert_eq!(
                    before.component(wire).unwrap().body(),
                    after.component(wire).unwrap().body(),
                    "{wire:#x}"
                );
            }
        }
        let ids_of = |entity: &EntityView<'_>| -> Vec<i64> {
            slots_of(entity, 0x1c0)
                .iter()
                .filter_map(held)
                .map(|(_, id)| id)
                .collect()
        };
        assert_eq!(ids_of(&after), [9_000, 9_001]);
        assert_eq!(ids_of(&before), ids_of(&after));
    }

    #[test]
    fn every_container_reads_back_with_its_size() {
        // Each container the model holds goes into the own entity whole, the client's reader
        // taking every slot (libretrv-entity's reader against the component schema), at its size.
        let players = PlayerBuilder::synthetic();
        let inventory = starters(&players);
        let profile = PlayerProfile::new("Zq", 0, [0.0; 3]).with_inventory(inventory.clone());
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let blob = players.own(&profile, &ids, 7).unwrap();
        let own = EntityView::parse(&blob).unwrap();
        for container in inventory.containers() {
            let wire = protocol::container_wire(container.kind());
            let body = own.component(wire).unwrap();
            let misfits: Vec<_> = body
                .notes()
                .iter()
                .filter(|note| {
                    matches!(
                        note,
                        libretrv_entity::Note::Mistyped { .. }
                            | libretrv_entity::Note::Unreadable { .. }
                    )
                })
                .collect();
            assert!(misfits.is_empty(), "{wire:#x}: {misfits:?}");
            match container.kind() {
                ContainerKind::Gems => {
                    let Some(Val::Map(classes)) = body.get(0, 0) else {
                        panic!("the gems");
                    };
                    assert_eq!(classes.len(), 18);
                }
                // An empty Escrow stays at the client's default (`container_of`).
                ContainerKind::Escrow => assert_eq!(body.get(0, 0), None),
                _ => assert_eq!(slots_of(&own, wire).len(), container.len(), "{wire:#x}"),
            }
        }
        // The auction, which the model does not hold, stays at the client's defaults.
        assert_eq!(own.component(0x2ca).unwrap().body(), [0x1e]);
    }

    #[test]
    fn the_head_takes_the_skins_scale_and_a_switch_rebuilds_the_class() {
        let profile = PlayerProfile::new("Zq", 0, [0.0, 0.0, 0.0]);
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let blob = builder().own(&profile, &ids, 7).unwrap();
        let entity = binfab::parse_entity(&blob).unwrap();
        let attachments = component(&entity, 0x178);
        assert_eq!(
            attachments.root().unwrap().get(2),
            Some(&Value::Fixed32(0.5f32.to_bits()))
        );
        // A switch rewrites exactly the class's components, with the new ids.
        let ids = OwnIds {
            entity: 5,
            embedded: vec![900, 901, 902, 903, 904, 905],
        };
        let switched = builder().class_switch(&profile, &ids).unwrap();
        let wires: Vec<u64> = switched.iter().map(|(w, _)| *w).collect();
        assert_eq!(wires, [0x14, 0x50, 0x52, 0x178, 0x194, 0x84]);
        for (wire, body) in &switched {
            assert!(binfab::parse_sections(body).is_complete(), "{wire:#x}");
        }
        let bar = binfab::parse_sections(&switched[4].1);
        let first = &bar.root().unwrap().items(0).unwrap()[0];
        let Value::Object(slot) = first else {
            panic!("a slot");
        };
        let Some(Value::Pointer(binfab::Pointer::Other(payload))) = slot.get(0) else {
            panic!("a prefab pointer");
        };
        assert!(matches!(
            binfab::read_delta_pointer(payload),
            binfab::DeltaPointer::Prefab { id: 900, .. }
        ));
    }

    /// The [`builder`] with the look of gear of a knight-like class 0: its melee weapon's part at
    /// `AP_r_prop` with the effects there, a hat and a face; a made-up weapon, hat, helmet and
    /// face; a hat style and a helmet style.
    fn dressed() -> PlayerBuilder {
        use super::super::look::{GearLooks, ItemLook, Style};
        use libretrv_content::tables::{Appearance, AttachPoint, appearance_type, item_type};
        let entry = |point: &str, item_type| AttachPoint {
            part: point.into(),
            effects: point.into(),
            item_type,
            part_mode: 0,
        };
        let entries = [(
            0,
            vec![
                entry("AP_r_prop", item_type::WEAPON_MELEE),
                entry("AP_hat", item_type::HAT),
                entry("AP_face", item_type::FACE),
            ],
        )]
        .into();
        let item = |blueprint: &str, item_type| ItemLook {
            blueprint: blueprint.into(),
            name_key: format!("${blueprint}"),
            description_key: String::new(),
            item_type,
            effects: String::new(),
        };
        let items = [
            (
                "equipment/starterweapon_zq".to_owned(),
                item("zq_sword.blueprint", item_type::WEAPON_MELEE),
            ),
            (
                "equipment/zq_hat".to_owned(),
                item("zq_hat.blueprint", item_type::HAT),
            ),
            (
                "equipment/zq_helm".to_owned(),
                item("zq_helm.blueprint", item_type::HAT),
            ),
            (
                "equipment/zq_face".to_owned(),
                item("zq_face.blueprint", item_type::FACE),
            ),
        ]
        .into();
        let style = |blueprint: &str, kind| Style {
            appearance: Appearance {
                blueprint: blueprint.into(),
                name_key: format!("${blueprint}_name"),
                description_key: format!("${blueprint}_desc"),
                appearance_type: kind,
                tags: Vec::new(),
                prefab: String::new(),
            },
            item_type: item_type::HAT,
            group: String::new(),
        };
        let styles = vec![
            style("zq_hat.blueprint", appearance_type::HAT),
            style("zq_helm.blueprint", appearance_type::HELMET),
            style("zq_crown.blueprint", appearance_type::HAT),
        ];
        builder().with_looks(GearLooks::from_parts(entries, items, styles))
    }

    /// The knight of [`dressed`] wearing `pieces` (slot type, prefab, id) in class 0's slots.
    fn wearing(players: &PlayerBuilder, pieces: &[(i64, &str, u64)]) -> PlayerProfile {
        let mut inventory = starters(players);
        let class = inventory.container_mut(ContainerKind::Class).unwrap();
        for (slot, prefab, id) in pieces {
            class.put(
                class_slot(0, *slot).unwrap(),
                Some(libretrv_world::inventory::Slot {
                    item: libretrv_world::inventory::Item {
                        id: libretrv_world::EntityId(*id),
                        prefab: (*prefab).into(),
                        data: libretrv_world::inventory::ItemData::Plain,
                        locked: None,
                        decay: Vec::new(),
                    },
                    count: 1,
                }),
            );
        }
        PlayerProfile::new("Zq", 0, [0.0; 3]).with_inventory(inventory)
    }

    #[test]
    fn a_built_player_wears_its_gear_and_styles_and_the_others_see_them() {
        let players = dressed();
        let crown = [(
            0,
            [(tables::item_type::HAT, "zq_crown.blueprint".to_owned())].into(),
        )]
        .into();
        let profile = wearing(
            &players,
            &[
                (slot_type::HAT, "equipment/zq_hat", 9_100),
                (slot_type::FACE, "equipment/zq_face", 9_101),
            ],
        )
        .with_styles(crown);
        let profile = owning_all(profile);
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let own_blob = players.own(&profile, &ids, 7).unwrap();
        let others_blob = players.others_entity(&profile, &ids, 7).unwrap();
        assert_eq!(misfits(&own_blob), []);
        for blob in [&own_blob, &others_blob] {
            let entity = EntityView::parse(blob).unwrap();
            // The starter sword at key 0, the styled hat at 1, the face at 2, the skin after.
            let Some(Val::Map(parts)) = entity.component(0x50).unwrap().get(0, 1) else {
                panic!("no parts");
            };
            let shown: Vec<(u64, String, String)> = parts
                .iter()
                .map(|(key, part)| match part {
                    Val::Obj(part) => (
                        *key,
                        match part.get(0, 1) {
                            Some(Val::Str(point)) => point.clone(),
                            _ => String::new(),
                        },
                        match part.get(0, 0) {
                            Some(Val::Str(blueprint)) => blueprint.clone(),
                            _ => String::new(),
                        },
                    ),
                    other => panic!("{other:?}"),
                })
                .collect();
            let row = |key: u64, point: &str, blueprint: &str| {
                (key, point.to_owned(), blueprint.to_owned())
            };
            assert_eq!(
                shown,
                [
                    row(0, "AP_r_prop", "zq_sword.blueprint"),
                    row(1, "AP_hat", "zq_crown.blueprint"),
                    row(2, "AP_face", "zq_face.blueprint"),
                    row(3, "AP_chest", "C_P_zq_torso"),
                    row(4, "AP_l_hand", "C_P_zq_L_hand"),
                ]
            );
            let head = entity.component(0xdc).unwrap();
            assert_eq!(head.get(0, 0), Some(Val::Int(1 | 4)));
            assert_eq!(head.get(0, 8), Some(Val::Str("zq_crown.blueprint".into())));
            assert_eq!(head.get(0, 9), Some(Val::Str("zq_face.blueprint".into())));
            let Some(Val::List(classes)) = entity.component(0x1b6).unwrap().get(0, 0) else {
                panic!("no styles");
            };
            assert_eq!(classes.len(), CLASS_COUNT);
            // The styled hat shows the style's model in its slot.
            let hat = &slots_of(&entity, 0x1c0)[class_slot(0, slot_type::HAT).unwrap()];
            let Val::Obj(hat) = hat else { panic!("a slot") };
            assert!(matches!(hat.get(0, 0), Some(Val::Prefab { overrides, .. })
                if overrides.iter().any(|(wire, _)| *wire == 0x4a)));
        }
        // Every style is owned under the switch (0x1BC field 0), none chosen there.
        let own = EntityView::parse(&own_blob).unwrap();
        let Some(Val::Obj(styles)) = own.component(0x1bc).unwrap().get(0, 0) else {
            panic!("no styles owned");
        };
        assert!(matches!(styles.get(0, 0), Some(Val::List(names)) if names.len() == 3));
        let Some(Val::List(hidden)) = own.component(0x84).unwrap().get(0, 2) else {
            panic!("no hide flags");
        };
        assert_eq!(hidden[5], Val::Int(0));
    }

    #[test]
    fn a_style_and_a_helmet_change_the_player_in_place() {
        let players = dressed();
        let ids = OwnIds {
            entity: 5,
            embedded: (300..300 + players.max_embedded() as u64).collect(),
        };
        let hat = wearing(
            &players,
            &[
                (slot_type::HAT, "equipment/zq_hat", 9_100),
                (slot_type::FACE, "equipment/zq_face", 9_101),
            ],
        );
        let crown = hat.clone().with_styles(
            [(
                0,
                [(tables::item_type::HAT, "zq_crown.blueprint".to_owned())].into(),
            )]
            .into(),
        );
        // The style: the hat changed in place (its new look to the owner, an empty change to the
        // others), its part replaced at its key, 0x1B6's class, the head's hat; no bar item, no
        // binding, no stat.
        let changes = players.changes(&hat, &ids, &crown, &ids).unwrap();
        assert_eq!(wires(&changes.own), [0x1c0, 0x50, 0x1b6, 0xdc]);
        assert_eq!(wires(&changes.others), [0x1c0, 0x50, 0x1b6, 0xdc]);
        let at = class_slot(0, slot_type::HAT).unwrap() as u64;
        let slot = |changes: &[(u64, Vec<u8>)]| match &patched(changes, 0x1c0)[..] {
            [(key, libretrv_entity::Change::Update(Val::Obj(slot)))] if *key == at => {
                slot.get(0, 0).cloned()
            }
            other => panic!("{other:?}"),
        };
        assert!(matches!(slot(&changes.own), Some(Val::Patch { changes })
            if changes.iter().map(|(w, _)| *w).collect::<Vec<_>>() == [0x4a, 0x62]));
        assert_eq!(slot(&changes.others), Some(Val::Patch { changes: vec![] }));
        let (_, rig) = changes.own.iter().find(|(w, _)| *w == 0x50).unwrap();
        let parts = ComponentView::parse_delta(0x50, rig)
            .unwrap()
            .patch(0, 1)
            .unwrap();
        assert_eq!(parts.entries.len(), 1);
        assert_eq!(parts.entries[0].0, 1);
        // Taken off: the hat's own look back, in place again.
        let back = players.changes(&crown, &ids, &hat, &ids).unwrap();
        assert_eq!(wires(&back.own), [0x1c0, 0x50, 0x1b6, 0xdc]);
        // A helmet over the face: the face's part goes and 0x84 field 2 hides it.
        let helm = wearing(
            &players,
            &[
                (slot_type::HAT, "equipment/zq_helm", 9_102),
                (slot_type::FACE, "equipment/zq_face", 9_101),
            ],
        );
        let changes = players.changes(&hat, &ids, &helm, &ids).unwrap();
        assert_eq!(wires(&changes.own), [0x50, 0x84, 0xdc]);
        let (_, equipment) = changes.own.iter().find(|(w, _)| *w == 0x84).unwrap();
        let hidden = ComponentView::parse_delta(0x84, equipment)
            .unwrap()
            .patch(0, 2)
            .unwrap();
        assert_eq!(
            hidden.entries,
            [(5, libretrv_entity::Change::Update(Val::Int(8)))]
        );
        let (_, rig) = changes.own.iter().find(|(w, _)| *w == 0x50).unwrap();
        let parts = ComponentView::parse_delta(0x50, rig)
            .unwrap()
            .patch(0, 1)
            .unwrap();
        assert_eq!(parts.removed, [2]);
    }

    /// The [`builder`] with a knight costume of two parts of its own, at another head scale and
    /// with an effect mapping, and a secondary skin.
    fn costumed() -> PlayerBuilder {
        use super::super::costume::Costumes;
        use libretrv_content::tables::{EffectMappings, ParticleMapping, SecondarySkin};
        let mut pirate = knight().skins["zq_lvl1"].clone();
        pirate.parts[0].model = "C_P_zq_pirate_torso".into();
        pirate.parts[1].model = "C_P_zq_pirate_hand".into();
        pirate.head_scale = Some(0.6);
        pirate.class = Some(0);
        pirate.effects = EffectMappings {
            particles: vec![ParticleMapping {
                name: "$VFX_ZQ_SWORD".into(),
                effect: "zq_pirate_sword.pkfx".into(),
                colors: None,
            }],
            sounds: Vec::new(),
        };
        let mut other = pirate.clone();
        other.class = Some(1);
        let bomb = SecondarySkin {
            effects: EffectMappings {
                particles: vec![ParticleMapping {
                    name: "$VFX_ZQ_BOMB".into(),
                    effect: "zq_bomb.pkfx".into(),
                    colors: None,
                }],
                sounds: Vec::new(),
            },
            name_key: "$zq_bomb".into(),
            group: "basic_bomb".into(),
        };
        builder().with_costumes(Costumes::from_parts(
            [
                ("zq_pirate".to_owned(), pirate),
                ("zq_gunner_pirate".to_owned(), other),
            ]
            .into(),
            [("zq_bomb".to_owned(), bomb)].into(),
            BTreeMap::new(),
        ))
    }

    #[test]
    fn a_costume_replaces_the_skins_parts_in_place() {
        let players = costumed();
        let ids = OwnIds {
            entity: 5,
            embedded: (300..300 + players.max_embedded() as u64).collect(),
        };
        let plain = owning_all(PlayerProfile::new("Zq", 0, [0.0; 3]));
        let mut pirate = plain.clone();
        pirate.costumes.insert(0, "zq_pirate".into());
        let changes = players.changes(&plain, &ids, &pirate, &ids).unwrap();
        // The two skin parts replaced at their keys, the class's costume, the attachments and
        // the effect mappings; no bar item, no binding.
        assert_eq!(wires(&changes.own), [0x50, 0x1ac, 0x178, 0x1ca]);
        assert_eq!(wires(&changes.others), [0x50, 0x1ac, 0x178, 0x1ca]);
        let (_, rig) = changes.own.iter().find(|(w, _)| *w == 0x50).unwrap();
        let parts = ComponentView::parse_delta(0x50, rig)
            .unwrap()
            .patch(0, 1)
            .unwrap();
        assert_eq!(
            parts
                .entries
                .iter()
                .map(|(key, _)| *key)
                .collect::<Vec<_>>(),
            [0, 1]
        );
        assert!(parts.removed.is_empty());
        assert_eq!(
            patched_in(&changes.own, 0x1ac, 1),
            [(
                0,
                libretrv_entity::Change::Update(Val::Str("zq_pirate".into()))
            )]
        );
        let (_, attachments) = changes.own.iter().find(|(w, _)| *w == 0x178).unwrap();
        let attachments = ComponentView::parse(0x178, attachments).unwrap();
        assert!(attachments.notes().is_empty());
        assert_eq!(attachments.get(0, 2), Some(Val::F32(0.6)));
        // The entity: the costume's parts, its name at the class, every skin owned (the switch).
        let blob = players.own(&pirate, &ids, 7).unwrap();
        assert_eq!(misfits(&blob), []);
        let entity = EntityView::parse(&blob).unwrap();
        let Some(Val::List(names)) = entity.component(0x1ac).unwrap().get(0, 1) else {
            panic!("no costumes");
        };
        assert_eq!(names[0], Val::Str("zq_pirate".into()));
        let Some(Val::Obj(owned)) = entity.component(0x1bc).unwrap().get(0, 4) else {
            panic!("no costumes owned");
        };
        assert!(matches!(owned.get(0, 0), Some(Val::List(names)) if names.len() == 2));
        assert!(matches!(
            entity.component(0x1ca).unwrap().get(0, 2),
            Some(Val::Map(particles)) if particles.len() == 1
        ));
        // Another class's costume is not worn; taken off, the level's skin comes back in place.
        let mut wrong = plain.clone();
        wrong.costumes.insert(0, "zq_gunner_pirate".into());
        assert_eq!(
            players.changes(&plain, &ids, &wrong, &ids).unwrap(),
            Changes::default()
        );
        let back = players.changes(&pirate, &ids, &plain, &ids).unwrap();
        assert_eq!(wires(&back.own), [0x50, 0x1ac, 0x178, 0x1ca]);
        // A secondary skin: the class's list and the effect mappings alone.
        let mut bomb = plain.clone();
        bomb.secondary.insert(0, vec!["zq_bomb".into()]);
        let changes = players.changes(&plain, &ids, &bomb, &ids).unwrap();
        assert_eq!(wires(&changes.own), [0x1ac, 0x1ca]);
    }

    #[test]
    fn a_banner_hangs_by_its_own_rig_and_the_others_get_its_entity() {
        // A banner is not a part of the player's rig: the client hangs the bound banner's own rig
        // at `AP_flag` (FACT, `FUN_1407c2b70`, `FUN_1407c0df0`). The others' view holds it in the
        // class inventory, bound by slot type 33, and the rig no `AP_flag` part.
        let players = dressed();
        let profile = wearing(
            &players,
            &[(slot_type::PVP_BANNER, "equipment/banner/zq_flag", 9_200)],
        );
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let blob = players.others_entity(&profile, &ids, 7).unwrap();
        let others = EntityView::parse(&blob).unwrap();
        let at = class_slot(0, slot_type::PVP_BANNER).unwrap();
        assert!(matches!(
            held(&slots_of(&others, 0x1c0)[at]),
            Some((path, 9_200)) if path == "equipment/banner/zq_flag"
        ));
        let Some(Val::List(bindings)) = others.component(0x84).unwrap().get(0, 0) else {
            panic!("no bindings");
        };
        let global = global_slot(ContainerKind::Class, at).unwrap();
        assert_eq!(bindings[slot_type::PVP_BANNER as usize], Val::Int(global));
        let Some(Val::Map(parts)) = others.component(0x50).unwrap().get(0, 1) else {
            panic!("no parts");
        };
        assert!(!parts.iter().any(|(_, part)| matches!(part, Val::Obj(part)
            if part.get(0, 1) == Some(&Val::Str("AP_flag".into())))));
    }

    #[test]
    fn the_player_is_alive_with_full_health_and_energy() {
        // Actions need current health above zero (FACT, FUN_1408cfd90); full means the stats'
        // maximum.
        let profile = PlayerProfile::new("Zq", 0, [0.0, 0.0, 0.0]);
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let blob = builder().own(&profile, &ids, 7).unwrap();
        let entity = binfab::parse_entity(&blob).unwrap();
        let health = component(&entity, 0x02);
        let root = health.root().unwrap();
        assert_eq!(root.get(22), Some(&Value::Fixed64(1000.0f64.to_bits())));
        assert_eq!(root.get(5), Some(&Value::Fixed32(100.0f32.to_bits())));
        let stats = component(&entity, 0x0e);
        let base = stats.root().unwrap().items(0).unwrap();
        assert_eq!(base.len(), STAT_COUNT);
        assert_eq!(base[MAX_HEALTH], Value::Fixed32(1000.0f32.to_bits()));
        assert_eq!(base[11], Value::Fixed32(1.0f32.to_bits()));
    }

    #[test]
    fn the_player_has_done_the_objective_that_unlocks_the_recall() {
        // The recall's requirements are that objective done or a mastery of 5, which trvd's
        // players do not have (RECALL_OBJECTIVE).
        let profile = PlayerProfile::new("Zq", 0, [0.0, 0.0, 0.0]);
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let blob = builder().own(&profile, &ids, 7).unwrap();
        let view = EntityView::parse_lenient(&blob).unwrap();
        let objectives = view.component(OBJECTIVES_COMPONENT).unwrap();
        let Some(Val::StrMap(done)) = objectives.get(0, 8) else {
            panic!("f8 holds the completed objectives");
        };
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].0, RECALL_OBJECTIVE);
        let Val::Obj(completion) = &done[0].1 else {
            panic!("an ObjectiveCompletion");
        };
        // When: a Unix time in milliseconds, as the official completions (13 digits), the same at
        // every build.
        assert_eq!(
            completion.get(0, 0),
            Some(&Val::I64(RECALL_OBJECTIVE_DONE_MS))
        );
    }

    #[test]
    fn a_base_stats_file_gives_its_array_and_a_bad_one_is_refused() {
        // Made-up values: stat i at i + 0.5.
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, lines: &[serde_json::Value]| {
            let path = dir.path().join(name);
            let text: Vec<String> = lines.iter().map(ToString::to_string).collect();
            std::fs::write(&path, text.join("\n") + "\n").unwrap();
            path
        };
        let meta = serde_json::json!({"type": "meta", "format": BASE_STATS_FORMAT});
        let stats: Vec<f32> = (0..STAT_COUNT).map(|i| i as f32 + 0.5).collect();
        let base = serde_json::json!({"type": "base", "stats": stats});
        let end = serde_json::json!({"type": "end"});
        let good = write("good.jsonl", &[meta.clone(), base.clone(), end.clone()]);
        let loaded = BaseStats::load(&good).unwrap();
        assert_eq!((loaded.0[0], loaded.0[46]), (0.5, 46.5));
        assert_eq!(loaded.max_health(), 2.5);
        let other = serde_json::json!({"type": "meta", "format": "trv-world-entry/2"});
        let short = serde_json::json!({"type": "base", "stats": [1.0, 2.0]});
        let mut no_health = stats.clone();
        no_health[MAX_HEALTH] = 0.0;
        let sick = serde_json::json!({"type": "base", "stats": no_health});
        for (name, lines) in [
            ("format", vec![other, base.clone(), end.clone()]),
            ("short", vec![meta.clone(), short, end.clone()]),
            ("sick", vec![meta.clone(), sick, end.clone()]),
            ("open", vec![meta.clone(), base.clone()]),
            ("headless", vec![base, meta, end]),
        ] {
            assert!(BaseStats::load(&write(name, &lines)).is_err(), "{name}");
        }
        assert!(BaseStats::load(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn a_player_with_modifiers_is_alive_with_its_stats_maximum() {
        // Level-1 records of 50 % more health and 20 more energy, and a power rank: the entity
        // carries the sheet libretrv-world holds, full health and energy are the sheet's stats 2
        // and 3, and the client's rules hold.
        use libretrv_world::stats::{Source, class_modifiers, context};
        let record = |stat, op, amount| libretrv_content::tables::Modifier {
            stat,
            op,
            amount,
            label: String::new(),
            flags: 3,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        };
        let levels = libretrv_content::tables::ClassGear {
            level_stats: BTreeMap::from([(
                1,
                vec![
                    record(2, libretrv_world::stats::op::MULTIPLY_SUM, 0.5),
                    record(3, libretrv_world::stats::op::ADD, 20.0),
                ],
            )]),
            ..libretrv_content::tables::ClassGear::default()
        };
        let mut sheet = StatSheet::new(BaseStats::of(Data::builtin()).0);
        sheet.set(Source::Class, class_modifiers(Some(&levels), 1, false));
        sheet.set_context(context(true));
        let profile = PlayerProfile::new("Zq", 0, [0.0, 0.0, 0.0]).with_stats(Some(sheet.clone()));
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let blob = builder().own(&profile, &ids, 7).unwrap();
        assert_eq!(libretrv_entity::rules::check_own_player(&blob), []);
        let entity = binfab::parse_entity(&blob).unwrap();
        let health = component(&entity, 0x02);
        assert_eq!(
            health.root().unwrap().get(22),
            Some(&Value::Fixed64(1500.0f64.to_bits()))
        );
        assert_eq!(
            health.root().unwrap().get(5),
            Some(&Value::Fixed32(120.0f32.to_bits()))
        );
        let view = libretrv_entity::EntityView::parse(&blob).unwrap();
        let stats = view.component(0x0e).unwrap();
        assert!(stats.notes().is_empty(), "{:?}", stats.notes());
        let Some(Val::Map(entries)) = stats.get(0, 1) else {
            panic!("no modifier map");
        };
        assert_eq!(
            entries.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            sheet.modifiers().keys().copied().collect::<Vec<_>>()
        );
        assert_eq!(stats.get(0, 5), Some(Val::Int(9)));
    }

    #[test]
    fn a_player_falls_is_drawn_and_collides_as_the_official_players_did() {
        // The gravity, scale, collision box and motion field every player entity of the goldens
        // carried, own and others' (OBSERVED); the client's defaults are -10, 1, (1, 1, 1) and 0.
        let profile = PlayerProfile::new("Zq", 0, [1.0, 2.0, 3.0]);
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let players = builder();
        for blob in [
            players.own(&profile, &ids, 7).unwrap(),
            players.others_entity(&profile, &ids, 7).unwrap(),
        ] {
            let entity = EntityView::parse(&blob).unwrap();
            let transform = entity.component(0x2e).unwrap();
            assert_eq!(transform.field(3), Some(Val::F32(-29.0)));
            assert_eq!(transform.field(4), Some(Val::F32(0.5)));
            assert_eq!(transform.field(0), Some(Val::Floats(vec![1.0, 2.0, 3.0])));
            let bounds = entity.component(0x2a).unwrap();
            assert_eq!(bounds.field(0), Some(Val::Floats(vec![0.43, 1.1, 0.43])));
            let motion = entity.component(0x22).unwrap();
            assert_eq!(motion.field(2), Some(Val::Int(2)));
        }
    }

    /// 0x0C {f0 0, f1 1, f2 0, f3 0}, as official players have it; a puppet's entity is the others'.
    #[test]
    fn the_own_and_the_others_entity_carry_the_players_team() {
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let players = builder();
        let profile = PlayerProfile::new("Zq", 0, [1.0, 2.0, 3.0]);
        for (whose, blob) in [
            ("own", players.own(&profile, &ids, 7).unwrap()),
            ("others'", players.others_entity(&profile, &ids, 7).unwrap()),
        ] {
            let entity = EntityView::parse(&blob).unwrap();
            let team = entity.component(wires::TEAM).unwrap();
            assert_eq!(team.sections().len(), 1, "{whose}");
            assert_eq!(team.fields(0), [0, 1, 2, 3], "{whose}");
            let fields: Vec<Option<Val>> = (0..4).map(|num| team.field(num)).collect();
            assert_eq!(
                fields,
                [0, protocol::PLAYER_TEAM, 0, 0].map(|value| Some(Val::I64(value))),
                "{whose}"
            );
        }
    }

    #[test]
    fn the_class_shows_its_level_ownership_and_body() {
        let profile = PlayerProfile::new("Zq", 0, [0.0, 0.0, 0.0]).with_owned([4]);
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let blob = builder().own(&profile, &ids, 7).unwrap();
        let entity = binfab::parse_entity(&blob).unwrap();
        let class = component(&entity, 0x14);
        let root = class.root().unwrap();
        assert_eq!(root.get(2).and_then(Value::as_zigzag), Some(0));
        for field in [0, 4] {
            let values: Vec<i64> = root
                .items(field)
                .unwrap()
                .iter()
                .map(|v| v.as_zigzag().unwrap())
                .collect();
            assert_eq!(values.len(), CLASS_COUNT);
            for (class, value) in values.iter().enumerate() {
                assert_eq!(
                    *value,
                    i64::from([0, 4].contains(&class)),
                    "field {field} class {class}"
                );
            }
        }
        // The rig: the class's skeleton and its level-1 skin's parts.
        let rig = component(&entity, 0x50);
        let root = rig.root().unwrap();
        assert_eq!(root.str(0), Some("zq_medium.skeleton.gr2"));
        let Some(Value::Map { entries, .. }) = root.get(1) else {
            panic!("parts");
        };
        assert_eq!(entries.len(), 2);
        let animation = component(&entity, 0x52);
        assert_eq!(animation.root().unwrap().str(0), Some("zq_medium.gsf"));
        // The name, in the entity's own section.
        let own = binfab::parse_sections(entity.component(0x00).unwrap());
        assert!(own.is_complete());
        assert_eq!(own.sections[1].str(2), Some("Zq"));
    }

    #[test]
    fn a_class_shows_its_progress_and_its_abilities_locked_above_its_level() {
        // The knight with a third ability that level 5 unlocks.
        let mut knight = knight();
        knight
            .abilities
            .push((5, item("abilities/zq/third", Some(18))));
        let builder = PlayerBuilder::from_parts(
            [(0, knight)].into(),
            vec![item("ability_dodge", Some(20))],
            Vec::new(),
            BaseStats::of(Data::builtin()),
        );
        let ids = OwnIds {
            entity: 5,
            embedded: vec![300, 301, 302, 303, 304],
        };
        let at = |level: u32| {
            PlayerProfile::new("Zq", 0, [0.0; 3])
                .with_progress([(0, Progress::at(level, 0))].into())
        };
        // Every ability is on the bar at every level, at its own slot.
        let paths = |level: u32| -> Vec<String> {
            builder
                .bar_at(0, at(level).level(), &ids)
                .into_iter()
                .map(|(path, _)| path)
                .collect()
        };
        let all = [
            "abilities/zq/basic",
            "abilities/zq/passive",
            "abilities/zq/third",
            "ability_dodge",
        ];
        assert_eq!(
            (paths(4), paths(5)),
            (
                all.map(String::from).to_vec(),
                all.map(String::from).to_vec()
            )
        );
        // The third is locked below level 5: its item core's field 1 true, the lock the client
        // draws; every bar item carries the item component's field 22, 1.
        let overrides = |level: u32, at_slot: usize| -> Vec<(u64, Vec<u8>)> {
            let blob = builder.own(&at(level), &ids, 7).unwrap();
            let entity = EntityView::parse(&blob).unwrap();
            let Some(Val::List(slots)) = entity.component(0x194).unwrap().field(0) else {
                panic!("the bar");
            };
            let Val::Obj(slot) = &slots[at_slot] else {
                panic!("a slot");
            };
            match slot.get(0, 0) {
                Some(Val::Prefab { overrides, .. }) => overrides.clone(),
                other => panic!("a prefab pointer: {other:?}"),
            }
        };
        let field_22 = (0x62, vec![0xe0, 0x02, 0x02, 0x1e]);
        let locked = (0x68, vec![0x10, 0x02, 0x1e]);
        assert_eq!(overrides(4, 2), [field_22.clone(), locked]);
        assert_eq!(overrides(5, 2), std::slice::from_ref(&field_22));
        assert_eq!(overrides(4, 0), std::slice::from_ref(&field_22));
        assert_eq!(overrides(4, 3), [field_22]);
        // The class progression holds the level and the experience into it of every owned
        // class, the start level for one without progress.
        let profile = PlayerProfile::new("Zq", 0, [0.0; 3])
            .with_owned([4])
            .with_progress([(0, Progress::at(6, 101))].into());
        let blob = builder.own(&profile, &ids, 7).unwrap();
        let entity = binfab::parse_entity(&blob).unwrap();
        let class = component(&entity, 0x14);
        let root = class.root().unwrap();
        let list = |field| -> Vec<i64> {
            root.items(field)
                .unwrap()
                .iter()
                .map(|v| v.as_zigzag().unwrap())
                .collect()
        };
        let (levels, experience) = (list(0), list(1));
        assert_eq!((levels[0], experience[0]), (6, 101));
        assert_eq!((levels[4], experience[4]), (1, 0));
        assert_eq!((levels[1], experience[1]), (0, 0));
        assert!(
            list(9).iter().all(|&p| p == 0),
            "no Paragon level below the cap"
        );
        // At the cap: the Paragon levels in field 9, which the HUD shows there, and the
        // experience into the next in field 10, not field 1.
        let capped = profile.with_progress([(0, Progress::stored(30, 1_234, 7))].into());
        let blob = builder.own(&capped, &ids, 7).unwrap();
        let entity = binfab::parse_entity(&blob).unwrap();
        let class = component(&entity, 0x14);
        let root = class.root().unwrap();
        let list = |field| -> Vec<i64> {
            root.items(field)
                .unwrap()
                .iter()
                .map(|v| v.as_zigzag().unwrap())
                .collect()
        };
        assert_eq!(
            (list(0)[0], list(1)[0], list(9)[0], list(10)[0]),
            (30, 0, 7, 1_234)
        );
        assert_eq!((list(9)[4], list(10)[4]), (0, 0));
    }

    /// The wires of `changes` and the entries of the vector field 0 of the delta of `wire`.
    fn patched(changes: &[(u64, Vec<u8>)], wire: u64) -> Vec<(u64, libretrv_entity::Change)> {
        let (_, body) = changes.iter().find(|(w, _)| *w == wire).unwrap();
        ComponentView::parse_delta(wire, body)
            .unwrap()
            .patch(0, 0)
            .unwrap()
            .entries
    }

    fn patched_in(
        changes: &[(u64, Vec<u8>)],
        wire: u64,
        num: u64,
    ) -> Vec<(u64, libretrv_entity::Change)> {
        let (_, body) = changes.iter().find(|(w, _)| *w == wire).unwrap();
        ComponentView::parse_delta(wire, body)
            .unwrap()
            .patch(0, num)
            .unwrap()
            .entries
    }

    fn wires(changes: &[(u64, Vec<u8>)]) -> Vec<u64> {
        changes.iter().map(|(wire, _)| *wire).collect()
    }

    #[test]
    fn a_level_up_unlocks_its_abilities_and_keeps_every_other_id() {
        use libretrv_entity::Change;

        // The knight with a third ability (slot type 18) and a second skin, both from level 5.
        let mut knight = knight();
        knight
            .abilities
            .push((5, item("abilities/zq/third", Some(18))));
        knight.look.skins.insert(5, "zq_lvl5".to_owned());
        let mut skin = knight.skins["zq_lvl1"].clone();
        skin.head_scale = Some(0.75);
        skin.parts[0].model = "C_P_zq_torso_lvl5".to_owned();
        knight.skins.insert("zq_lvl5".to_owned(), skin);
        let costumes = Costumes::from_parts(knight.skins.clone(), BTreeMap::new(), BTreeMap::new());
        let builder = PlayerBuilder::from_parts(
            [(0, knight)].into(),
            vec![item("ability_dodge", Some(20))],
            Vec::new(),
            BaseStats::of(Data::builtin()),
        );
        let ids = OwnIds {
            entity: 5,
            embedded: (300..300 + builder.max_embedded() as u64).collect(),
        };
        let at = |level: u32| {
            PlayerProfile::new("Zq", 0, [0.0; 3])
                .with_progress([(0, Progress::at(level, 0))].into())
        };
        // Every item holds its slot and id at either level, the third ability locked at 4.
        let bar = |level: u32| builder.bar_at(0, at(level).level(), &ids);
        assert_eq!(
            bar(4),
            [
                ("abilities/zq/basic".to_owned(), 300),
                ("abilities/zq/passive".to_owned(), 301),
                ("abilities/zq/third".to_owned(), 302),
                ("ability_dodge".to_owned(), 303),
            ]
        );
        assert_eq!(bar(5), bar(4));
        // From level 5 the second skin is the player's own, which 0x1BC field 4 lists.
        let dressed = builder.clone().with_costumes(costumes);
        let skins = |level: u32| {
            let body = dressed.collections_body(&at(level)).unwrap();
            let view = ComponentView::parse(0x1bc, &body).unwrap();
            let Some(Val::Obj(skins)) = view.get(0, 4) else {
                panic!("no field 4");
            };
            skins.get(0, 0).cloned()
        };
        let listed = |names: &[&str]| {
            Some(Val::List(
                names.iter().map(|n| Val::Str((*n).into())).collect(),
            ))
        };
        assert_eq!(skins(4), listed(&["zq_lvl1"]));
        assert_eq!(skins(5), listed(&["zq_lvl1", "zq_lvl5"]));
        // From 4 to 5: the class progression, the third ability unlocked in place, its entity
        // kept (`01 00`, the item core's lock alone), and the rig, the worn skin's name and the
        // attachments of the new skin; the others the same but the class progression. Its
        // binding stays.
        let changes = builder.changes(&at(4), &ids, &at(5), &ids).unwrap();
        assert_eq!(wires(&changes.own), [0x14, 0x194, 0x50, 0x1ac, 0x178]);
        assert_eq!(wires(&changes.others), [0x194, 0x50, 0x1ac, 0x178]);
        // The new skin's one new part goes in place, at its key; the other parts stay.
        let (_, rig) = changes.own.iter().find(|(w, _)| *w == 0x50).unwrap();
        let parts = ComponentView::parse_delta(0x50, rig)
            .unwrap()
            .patch(0, 1)
            .unwrap();
        assert_eq!((parts.count, parts.entries.len()), (2, 1));
        assert!(
            matches!(&parts.entries[0], (0, Change::Replace(Val::Obj(part)))
            if part.get(0, 0) == Some(&Val::Str("C_P_zq_torso_lvl5".into())))
        );
        let [(2, Change::Update(Val::Obj(held)))] = &patched(&changes.own, 0x194)[..] else {
            panic!("one slot: {:?}", patched(&changes.own, 0x194));
        };
        assert_eq!(
            held.get(0, 0),
            Some(&Val::Patch {
                changes: vec![(0x68, vec![0x10, 0x00, 0x1e])]
            })
        );
        assert_eq!(held.get(0, 1), None, "the count stays");
        // The role of the ability it unlocks is the one to renew: with its fresh id, the slot
        // holds the ability anew, unlocked, and its slot type is bound to the slot again.
        assert_eq!(builder.renewed_roles(&at(4), &at(5)), [2]);
        let mut renewed = ids.clone();
        renewed.embedded[2] = 999;
        let changes = builder.changes(&at(4), &ids, &at(5), &renewed).unwrap();
        assert_eq!(wires(&changes.own), [0x14, 0x194, 0x50, 0x1ac, 0x178, 0x84]);
        let [(2, Change::Update(Val::Obj(held)))] = &patched(&changes.own, 0x194)[..] else {
            panic!("one slot: {:?}", patched(&changes.own, 0x194));
        };
        assert!(matches!(
            held.get(0, 0),
            Some(Val::Prefab { path, id: 999, overrides })
                if path == "abilities/zq/third" && overrides.iter().all(|(w, _)| *w != 0x68)
        ));
        assert_eq!(
            patched(&changes.own, 0x84),
            [(18, Change::Update(Val::Int(402)))]
        );
        // A grant within a level changes the class progression alone.
        let more = at(5).with_progress([(0, Progress::at(5, 3))].into());
        let changes = builder.changes(&at(5), &ids, &more, &ids).unwrap();
        assert_eq!(wires(&changes.own), [0x14]);
        assert!(changes.others.is_empty());
        // Nothing changed, nothing goes.
        assert_eq!(
            builder.changes(&at(5), &ids, &at(5), &ids).unwrap(),
            Changes::default()
        );
    }

    #[test]
    fn a_level_that_takes_an_item_away_empties_its_slot_and_keeps_every_other_id() {
        use libretrv_entity::Change;

        // A stand-in passive P0 from level 1 that level 3 takes away, giving P and D.
        let mut class = knight();
        let (p0, s, p, d) = (
            "abilities/zq/p0",
            "abilities/zq/s",
            "abilities/zq/p",
            "abilities/zq/d",
        );
        class.abilities = vec![
            (1, item(p0, Some(15))),
            (1, item(s, Some(1))),
            (3, item(p, Some(15))),
            (3, item(d, Some(2))),
        ];
        class.look.removed = [(3, vec![format!("{p0}.prefab")])].into();
        let builder = PlayerBuilder::from_parts(
            [(0, class)].into(),
            vec![item("ability_dodge", Some(20))],
            Vec::new(),
            BaseStats::of(Data::builtin()),
        );
        let ids = OwnIds {
            entity: 5,
            embedded: (300..300 + builder.max_embedded() as u64).collect(),
        };
        let at = |level: u32| {
            PlayerProfile::new("Zq", 0, [0.0; 3])
                .with_progress([(0, Progress::at(level, 0))].into())
        };
        let usable = |level: u32| {
            builder.usable_bar_at(0, level.into(), None, &BTreeMap::new(), false, &ids)
        };
        let held = |path: &str, id| (path.to_owned(), id);
        // At level 2 P0 is held and bound at 15, P and D locked.
        assert_eq!(
            usable(2),
            [held(p0, 300), held(s, 301), held("ability_dodge", 304)]
        );
        let none = BTreeMap::new();
        let st15 = |level: u32| {
            bindings(
                &builder.bare_layout(0, level.into(), &none, false),
                &at(level),
            )[15]
        };
        assert_eq!(st15(2), BAR_BASE);
        // At level 3 P is held in its place, every other item at its id; what `worn` wears.
        let three = [
            held(s, 301),
            held(p, 302),
            held(d, 303),
            held("ability_dodge", 304),
        ];
        assert_eq!(usable(3), three);
        assert_eq!(st15(3), BAR_BASE + 2);
        // The level up renews P0's role with P's and D's, and writes the bar once: an empty slot
        // where P0 stood, P and D placed anew, 15 bound to P's slot.
        assert_eq!(builder.renewed_roles(&at(2), &at(3)), [0, 2, 3]);
        let mut renewed = ids.clone();
        for role in [0, 2, 3] {
            renewed.embedded[role] = 900 + role as u64;
        }
        let changes = builder.changes(&at(2), &ids, &at(3), &renewed).unwrap();
        assert_eq!(
            wires(&changes.own).iter().filter(|w| **w == 0x194).count(),
            1
        );
        let bar = patched(&changes.own, 0x194);
        assert_eq!(
            bar.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(),
            [0, 2, 3]
        );
        assert_eq!(bar[0].1, Change::Update(protocol::empty_slot()));
        for ((_, change), (path, id)) in bar[1..].iter().zip([(p, 902), (d, 903)]) {
            assert!(
                matches!(change, Change::Update(Val::Obj(slot))
                    if matches!(slot.get(0, 0), Some(Val::Prefab { path: at, id: i, .. })
                        if at == path && *i == id)),
                "{change:?}"
            );
        }
        let bound = patched(&changes.own, 0x84);
        assert!(
            bound.contains(&(15, Change::Update(Val::Int(BAR_BASE + 2)))),
            "{bound:?}"
        );
    }

    #[test]
    fn no_level_up_of_any_class_replaces_an_item() {
        // The install's classes when there is one, else the synthetic ones: from each level to
        // the next every item held stays at its slot with its id, but one the level takes away
        // (the Dino Tamer's level 3 alone, FACT), and the changes build.
        let install = install();
        let real = install.is_some();
        let players = install.map_or_else(PlayerBuilder::synthetic, |install| {
            PlayerBuilder::load(&install, BaseStats::of(Data::builtin())).unwrap()
        });
        let mut taken = Vec::new();
        let ids = OwnIds {
            entity: 5,
            embedded: (300..300 + players.max_embedded() as u64).collect(),
        };
        for class in players.classes().collect::<Vec<_>>() {
            let at = |level: u32| {
                PlayerProfile::new("Zq", class, [0.0; 3])
                    .with_progress([(class, Progress::at(level, 0))].into())
            };
            for level in 2..=30u32 {
                let held = |level: u32| {
                    players
                        .layout(
                            class,
                            u64::from(level),
                            players.chosen(None),
                            &BTreeMap::new(),
                            false,
                            &ids,
                        )
                        .bar
                        .into_iter()
                        .map(|(slot, item, id)| (slot, item.path.clone(), id))
                        .collect::<Vec<_>>()
                };
                let (was, now) = (held(level - 1), held(level));
                let gone = was.iter().filter(|item| !now.contains(item));
                taken.extend(gone.map(|(_, path, _)| (class, level, path.clone())));
                players
                    .changes(&at(level - 1), &ids, &at(level), &ids)
                    .unwrap();
            }
        }
        let removal = (
            14,
            3,
            "abilities/dinotamer/passive_spawnmeatenergy_inactive".to_owned(),
        );
        assert_eq!(
            taken,
            real.then_some(removal).into_iter().collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_class_switch_replaces_the_class_s_abilities_alone() {
        use libretrv_entity::Change;

        // The synthetic knight to the synthetic ice mage, each with two abilities of its own.
        let players = PlayerBuilder::synthetic();
        // Both with the same subclass, whose passive stays.
        let subclass: BTreeMap<i64, i64> = [(0, 2), (6, 2)].into();
        let knight = PlayerProfile::new("Zq", 0, [0.0; 3])
            .with_owned(vec![0, 6])
            .with_subclasses(subclass.clone());
        let icemage = PlayerProfile::new("Zq", 6, [0.0; 3])
            .with_owned(vec![0, 6])
            .with_subclasses(subclass);
        let before_ids = OwnIds {
            entity: 5,
            embedded: (300..300 + players.max_embedded() as u64).collect(),
        };
        // The roles of the two class abilities get fresh ids; the generic abilities' and the
        // collectables' keep theirs.
        let roles = players.renewed_roles(&knight, &icemage);
        assert_eq!(roles, [0, 1]);
        let mut after_ids = before_ids.clone();
        after_ids.embedded[..2].copy_from_slice(&[900, 901]);
        let changes = players
            .changes(&knight, &before_ids, &icemage, &after_ids)
            .unwrap();
        // The head's f7, the class (OBSERVED aw's switch).
        let switched = [0x14, 0x52, 0x194, 0x50, 0x178, 0x84, 0xdc];
        assert_eq!(wires(&changes.own), switched);
        assert_eq!(wires(&changes.others), switched);
        // The bar's delta holds the two slots of the class's abilities alone, the ice mage's
        // with the fresh ids.
        let slots: Vec<(u64, String, i64)> = patched(&changes.own, 0x194)
            .into_iter()
            .map(|(slot, change)| match change {
                Change::Update(Val::Obj(held)) => match held.get(0, 0) {
                    Some(Val::Prefab { path, id, .. }) => (slot, path.clone(), *id),
                    other => panic!("slot {slot}: {other:?}"),
                },
                other => panic!("slot {slot}: {other:?}"),
            })
            .collect();
        let ability = |n: &str| format!("abilities/{SYNTHETIC_MARK}/icemage/{n}");
        assert_eq!(
            slots,
            [(0, ability("basic"), 900), (1, ability("passive"), 901)]
        );
        // Every other item keeps its slot and its id.
        let (was, now) = (players.bar(0, &before_ids), players.bar(6, &after_ids));
        assert_eq!(was[2..], now[2..]);
        // The others' class progression is their view of it: the active class alone.
        let (_, seen) = changes.others.iter().find(|(w, _)| *w == 0x14).unwrap();
        let class = ComponentView::parse(0x14, seen).unwrap();
        assert_eq!(
            (class.fields(0), class.field(2)),
            (vec![2], Some(Val::Int(6)))
        );
        // Back to the same class nothing changes.
        let same = players
            .changes(&icemage, &after_ids, &icemage, &after_ids)
            .unwrap();
        assert_eq!(same, Changes::default());
    }

    #[test]
    fn no_class_switch_replaces_a_generic_ability_or_a_collectable() {
        // The install's classes when there is one, else the synthetic ones: from every class to
        // every other, the roles renewed are the class abilities', and the bar's delta touches
        // their slots alone.
        let players = install().map_or_else(PlayerBuilder::synthetic, |install| {
            PlayerBuilder::load(&install, BaseStats::of(Data::builtin())).unwrap()
        });
        let ids = OwnIds {
            entity: 5,
            embedded: (300..300 + players.max_embedded() as u64).collect(),
        };
        // The largest bar, its subclass passive's slot too, fits the 60 (43 roles on 103-457).
        assert!(players.max_embedded() <= BAR_SLOTS);
        let classes: Vec<i64> = players.classes().collect();
        // Every class with the first one as its subclass, whose passive no switch replaces.
        let subclasses: BTreeMap<i64, i64> = classes.iter().map(|c| (*c, classes[0])).collect();
        let at = |class: i64| {
            PlayerProfile::new("Zq", class, [0.0; 3])
                .with_progress([(class, Progress::at(30, 0))].into())
                .with_subclasses(subclasses.clone())
        };
        for from in &classes {
            for to in &classes {
                let roles = players.renewed_roles(&at(*from), &at(*to));
                assert!(
                    roles.iter().all(|role| *role < players.ability_roles()),
                    "{from} to {to}: {roles:?}"
                );
                let mut renewed = ids.clone();
                for role in &roles {
                    renewed.embedded[*role] += 1000;
                }
                let changes = players
                    .changes(&at(*from), &ids, &at(*to), &renewed)
                    .unwrap();
                if from == to {
                    assert!(roles.is_empty() && changes == Changes::default());
                    continue;
                }
                if changes.own.iter().any(|(w, _)| *w == 0x194) {
                    let touched = patched(&changes.own, 0x194);
                    assert!(
                        touched
                            .iter()
                            .all(|(slot, _)| (*slot as usize) < players.ability_roles()),
                        "{from} to {to}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_newly_chosen_collectable_replaces_its_slot_alone() {
        use libretrv_entity::Change;

        let players = PlayerBuilder::synthetic();
        let before_ids = OwnIds {
            entity: 5,
            embedded: (300..300 + players.max_embedded() as u64).collect(),
        };
        let role = players.collectable_role(22).unwrap();
        let mut after_ids = before_ids.clone();
        after_ids.embedded[role] = 999;
        let magrider = format!("collections/magrider/{SYNTHETIC_MARK}_2");
        let before = owning_all(PlayerProfile::new("Zq", 0, [0.0; 3]));
        let after = before.clone().with_selected([(5, magrider.clone())].into());
        let changes = players
            .changes(&before, &before_ids, &after, &after_ids)
            .unwrap();
        // The magrider's slot with the new one and its fresh id, the slot type 22 bound to it
        // again, and the collections for the own entity alone.
        assert_eq!(wires(&changes.own), [0x194, 0x84, 0x1bc]);
        assert_eq!(wires(&changes.others), [0x194, 0x84]);
        let [(slot, Change::Update(Val::Obj(held)))] = &patched(&changes.own, 0x194)[..] else {
            panic!("one slot: {:?}", patched(&changes.own, 0x194));
        };
        assert!(matches!(
            held.get(0, 0),
            Some(Val::Prefab { path, id: 999, .. }) if *path == magrider
        ));
        let global = BAR_BASE + i64::try_from(*slot).unwrap();
        assert_eq!(
            patched(&changes.own, 0x84),
            [(22, Change::Update(Val::Int(global)))]
        );
        // Every other item keeps its slot and its id.
        let (was, now) = (players.bar(0, &before_ids), players.bar(0, &after_ids));
        assert_eq!(was.len(), now.len());
        let differ = was.iter().zip(&now).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 1);
    }

    #[test]
    fn a_swap_takes_its_from_s_slot_under_a_fresh_id_and_gives_it_back() {
        use libretrv_entity::Change;

        // The synthetic knight's basic attack (slot type 17) and passive (15), each swapped for a
        // made-up item of its slot type.
        let players = PlayerBuilder::synthetic();
        let ability = |n: &str| format!("abilities/{SYNTHETIC_MARK}/knight/{n}");
        let swap = |from: &str, to: &str, t| {
            let to = Equippable {
                path: ability(to),
                slot_type: Some(t),
            };
            (ability(from), to)
        };
        let swaps = BTreeMap::from([swap("basic", "shards", 17), swap("passive", "chill", 15)]);
        let plain = PlayerProfile::new("Zq", 0, [0.0; 3]);
        let swapped = plain.clone().with_swaps(swaps.clone());
        let ids = OwnIds {
            entity: 5,
            embedded: (300..300 + players.max_embedded() as u64).collect(),
        };
        // The bar's delta holds the two slots under fresh ids, and the bindings of their slot
        // types go again, unchanged; the others get the same.
        let renew = |from: &PlayerProfile, to: &PlayerProfile, ids: &OwnIds, fresh: [u64; 2]| {
            assert_eq!(players.renewed_roles(from, to), [0, 1]);
            let mut renewed = ids.clone();
            renewed.embedded[..2].copy_from_slice(&fresh);
            let changes = players.changes(from, ids, to, &renewed).unwrap();
            assert_eq!(wires(&changes.own), [0x194, 0x84]);
            assert_eq!(changes.others, changes.own);
            let slots: Vec<(u64, String, i64)> = patched(&changes.own, 0x194)
                .into_iter()
                .map(|(slot, change)| match change {
                    Change::Update(held_slot) => {
                        let (path, id) = held(&held_slot).unwrap();
                        (slot, path, id)
                    }
                    other => panic!("slot {slot}: {other:?}"),
                })
                .collect();
            let bindings = [
                (15, Change::Update(Val::Int(BAR_BASE + 1))),
                (17, Change::Update(Val::Int(BAR_BASE))),
            ];
            assert_eq!(patched(&changes.own, 0x84), bindings);
            (slots, renewed)
        };
        let (slots, fresh) = renew(&plain, &swapped, &ids, [900, 901]);
        assert_eq!(
            slots,
            [(0, ability("shards"), 900), (1, ability("chill"), 901)]
        );
        let usable = players.usable_bar_at(0, swapped.level(), None, &swaps, false, &fresh);
        assert_eq!(
            usable[..2],
            [(ability("shards"), 900), (ability("chill"), 901)]
        );
        assert!(
            usable
                .iter()
                .all(|(path, _)| *path != ability("basic") && *path != ability("passive"))
        );
        // Without the swaps, the abilities come back under two more fresh ids.
        let (slots, back) = renew(&swapped, &plain, &fresh, [902, 903]);
        assert_eq!(
            slots,
            [(0, ability("basic"), 902), (1, ability("passive"), 903)]
        );
        let usable = players.usable_bar_at(0, plain.level(), None, &BTreeMap::new(), false, &back);
        assert_eq!(
            usable[..2],
            [(ability("basic"), 902), (ability("passive"), 903)]
        );
    }

    /// A gem's swap of the class's fuel picker for another
    /// of its slot type lays the other's tiers at the tier roles, in place of the picker's own.
    #[test]
    fn a_swapped_fuel_picker_lays_its_own_tiers_at_the_tier_roles() {
        use tables::{AbilityUse, AbilityUses, FUEL_PICK_USE, FuelPick, MELEE_COMPONENT, UseKind};
        let ability = |n: &str| format!("abilities/{SYNTHETIC_MARK}/knight/{n}");
        let tier = |n: &&str| AbilityUse {
            path: ability(n),
            components: vec![MELEE_COMPONENT],
            slot_type: Some(24),
            kind: UseKind::Melee(Default::default()),
            ..AbilityUse::default()
        };
        let picker = |n: &str, tiers: &[&str]| {
            let at = (1u8..).map(f32::from).zip(tiers.iter().map(|n| ability(n)));
            let pick = FuelPick {
                kind: 2,
                tiers: at.collect(),
                ..FuelPick::default()
            };
            let picker = AbilityUse {
                path: ability(n),
                components: vec![FUEL_PICK_USE],
                slot_type: Some(17),
                kind: UseKind::FuelPick(pick),
                ..AbilityUse::default()
            };
            [vec![picker], tiers.iter().map(tier).collect()].concat()
        };
        let uses = [
            picker("basic", &["a1", "a2"]),
            picker("big", &["b1", "b2", "b3"]),
        ]
        .concat();
        let kit: Vec<String> = uses.iter().map(|ability| ability.path.clone()).collect();
        let abilities = AbilityUses::from_uses(uses)
            .with_class("knight", kit.iter().map(String::as_str))
            .with_readiness(&tables::Prefabs::default());
        let players = PlayerBuilder::synthetic().with_tiers(&abilities);
        let ids = OwnIds {
            entity: 5,
            embedded: (300..300 + players.max_embedded() as u64).collect(),
        };
        let level = PlayerProfile::new("Zq", 0, [0.0; 3]).level();
        let last = |swaps: &BTreeMap<String, Equippable>, n| {
            let bar = players.usable_bar_at(0, level, None, swaps, true, &ids);
            bar[bar.len() - n..].to_vec()
        };
        // The tier roles are the last three ids; the picker's two tiers take the first two.
        let role = |k: u64| 300 + players.max_embedded() as u64 - 3 + k;
        let own = [(ability("a1"), role(0)), (ability("a2"), role(1))];
        assert_eq!(last(&BTreeMap::new(), 2), own);
        let big = Equippable {
            path: ability("big"),
            slot_type: Some(17),
        };
        let swaps = BTreeMap::from([(ability("basic"), big)]);
        let tiers = ["b1", "b2", "b3"].into_iter().zip(0..);
        let swapped: Vec<(String, u64)> = tiers.map(|(n, k)| (ability(n), role(k))).collect();
        assert_eq!(last(&swaps, 3), swapped);
        // A class item that is one of its tiers is laid once, as the tier (the Tomb Raiser's).
        let mut body = knight_of(0);
        body.abilities = vec![
            (1, item(&ability("basic"), Some(17))),
            (1, item(&ability("a1"), None)),
        ];
        let base = BaseStats::of(libretrv_world::data::Data::builtin());
        let players = PlayerBuilder::from_parts(BTreeMap::from([(0, body)]), vec![], vec![], base);
        let players = players.with_tiers(&abilities);
        let ids = OwnIds {
            entity: 5,
            embedded: (300..300 + players.max_embedded() as u64).collect(),
        };
        let bar = players.usable_bar_at(0, level, None, &BTreeMap::new(), true, &ids);
        let laid: Vec<&String> = bar.iter().map(|(path, _)| path).collect();
        assert_eq!(laid, [&ability("basic"), &ability("a1"), &ability("a2")]);
        let role = |k: u64| 300 + players.max_embedded() as u64 - 3 + k;
        let own = [(ability("a1"), role(0)), (ability("a2"), role(1))];
        assert_eq!(bar[1..], own);
    }

    #[test]
    fn a_player_owns_the_defaults_and_what_it_earned_and_holds_the_chosen_ones() {
        use tables::collection_type::{EQUIPMENT_APPEARANCE, RECIPE, SKIN};

        let players = PlayerBuilder::synthetic();
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let mount = |n: u32| format!("collections/mount/{SYNTHETIC_MARK}_{n}");
        let earned = |keys: &[(i64, String)]| {
            let mut collected = super::super::Collected::default();
            for (kind, key) in keys {
                collected.insert(*kind, key.clone());
            }
            collected
        };
        let profile = |selected: BTreeMap<i64, String>| {
            PlayerProfile::new("Zq", 0, [0.0; 3]).with_selected(selected)
        };
        let all = |p: PlayerProfile| {
            let collected = super::super::Collected {
                all: true,
                ..p.collected.clone()
            };
            p.with_collected(collected)
        };
        let collections = |profile: &PlayerProfile| {
            let own = players.own(profile, &ids, 7).unwrap();
            let entity = EntityView::parse(&own).unwrap();
            entity.component(0x1bc).unwrap().body().to_vec()
        };
        let field = |body: &[u8], number: u64| {
            let view = ComponentView::parse(0x1bc, body).unwrap();
            let Some(Val::Obj(kind)) = view.get(0, number) else {
                panic!("field {number}");
            };
            (kind.get(0, 0).cloned(), kind.get(0, 1).cloned())
        };
        let list = |keys: &[String]| Some(Val::List(keys.iter().cloned().map(Val::Str).collect()));
        let each = |key: String| Some(Val::List(vec![Val::Str(key); 18]));
        // A new player owns its default mount alone, chosen for all 18 classes, and of the other
        // kinds the default magrider and flask; no style.
        let new = profile(BTreeMap::new());
        let body = collections(&new);
        assert_eq!(field(&body, 2), (list(&[mount(1)]), each(mount(1))));
        let flask = format!("collections/flask/{SYNTHETIC_MARK}_1");
        assert_eq!(field(&body, 7).0, list(&[flask]));
        assert_eq!(field(&body, 9).0, list(&[]), "no tome");
        assert_eq!(field(&body, 0).0, list(&[]), "no style");
        // An earned mount: owned, and a choice of it in 0x1BC and on the bar.
        let row = earned(&[(2, mount(2))]);
        let picked = profile([(2, mount(2))].into()).with_collected(row);
        let body = collections(&picked);
        assert_eq!(
            field(&body, 2),
            (list(&[mount(1), mount(2)]), each(mount(2)))
        );
        let bodies = players.class_switch(&picked, &ids).unwrap();
        let (_, bar) = bodies.iter().find(|(wire, _)| *wire == 0x194).unwrap();
        let bar = ComponentView::parse(0x194, bar).unwrap();
        let Some(Val::List(slots)) = bar.get(0, 0) else {
            panic!("the bar");
        };
        let paths: Vec<String> = slots
            .iter()
            .filter_map(|slot| match slot {
                Val::Obj(obj) => match obj.get(0, 0) {
                    Some(Val::Prefab { path, .. }) => Some(path.clone()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert!(paths.contains(&mount(2)), "{paths:?}");
        assert!(!paths.contains(&mount(1)), "{paths:?}");
        // A choice it does not own, or the builder does not know, falls back to the default.
        for key in [mount(2), "collections/mount/nope".into()] {
            let body = collections(&profile([(2, key)].into()));
            assert_eq!(field(&body, 2).1, each(mount(1)));
        }
        assert!(players.collectable(2, &mount(2)).is_some());
        assert!(players.collectable(7, &mount(2)).is_none());
        // The switch owns every collectable of every kind but the recipes, and the style; the
        // rows stay what they are.
        let body = collections(&all(new.clone()));
        for (number, dir, first) in [
            (2, "collections/mount", "1"),
            (7, "collections/flask", "1"),
            (9, "collections/tome", "1"),
            (10, "collections/boat", "1"),
            (11, "collections/sail", "1"),
            (12, "collections/fishing", "1"),
            (14, "collections/flask", "effect_1"),
        ] {
            let Some(Val::List(owned)) = field(&body, number).0 else {
                panic!("field {number}'s owned");
            };
            assert_eq!(owned.len(), 2, "field {number}");
            let key = format!("{dir}/{SYNTHETIC_MARK}_{first}");
            assert_eq!(owned[0], Val::Str(key), "field {number}");
        }
        let blade = format!("{SYNTHETIC_MARK}_blade.blueprint");
        assert_eq!(field(&body, 0).0, list(std::slice::from_ref(&blade)));
        assert!(!players.owns(&all(new.clone()), RECIPE, "recipe_zq"));
        assert!(!players.earned(&all(new.clone()), 2, &mount(2)));
        // A costume brings its style (the unlocks' child rule); the default is no row to write.
        let costume = format!("{SYNTHETIC_MARK}_knight_costume");
        assert_eq!(
            players.collectables_given([(SKIN, costume.as_str()), (2, &mount(1))]),
            [
                (SKIN, costume.clone()),
                (EQUIPMENT_APPEARANCE, blade.clone())
            ]
        );
        // A stored costume it does not own is not worn; the worn level skin is always owned.
        let dressed = new
            .clone()
            .with_costumes([(0, costume.clone())].into(), BTreeMap::new());
        assert!(players.owned_view(dressed.clone(), &[]).costumes.is_empty());
        let owning = dressed.with_collected(earned(&[(SKIN, costume.clone())]));
        assert_eq!(players.owned_view(owning, &[]).costumes.len(), 1);
        let level_skin = format!("{SYNTHETIC_MARK}_knight_lvl1");
        assert!(players.owns(&new, SKIN, &level_skin));
        assert!(!players.owns(&new, SKIN, &format!("{SYNTHETIC_MARK}_gunslinger_lvl1")));
        // A ride holds what it rides on the bar, owned.
        let ridden = [(2, mount(2))];
        let held = players.owned_view(new.clone(), &ridden);
        assert_eq!(field(&collections(&held), 2).1, each(mount(2)));
        // An empty choice leaves the kind's slot empty; without a choice a kind with neither a
        // default nor an earned one stands empty, and with the switch every kind but the
        // emblems and the ally stands there.
        let on_bar = |p: &PlayerProfile| -> Vec<String> {
            players
                .chosen_on_bar(p)
                .into_iter()
                .map(|(path, _)| path.to_owned())
                .collect()
        };
        let cleared = profile([(2, String::new())].into());
        assert!(
            !on_bar(&cleared)
                .iter()
                .any(|p| p.starts_with("collections/mount/"))
        );
        assert_eq!(
            on_bar(&new).len(),
            3,
            "the mount, the magrider and the flask"
        );
        let shown = on_bar(&all(new.clone()));
        assert_eq!(
            shown.len(),
            COLLECTION_KINDS.len() - 3,
            "every kind but the two emblems and the ally"
        );
        // The emblems stand in the flask only once put there, and only while owned.
        assert!(!shown.iter().any(|p| p.contains("_effect_")), "{shown:?}");
        let emblem = format!("collections/flask/{SYNTHETIC_MARK}_effect_1");
        let placed = new.clone().with_emblems([String::new(), emblem.clone()]);
        assert!(!on_bar(&placed).contains(&emblem));
        assert!(on_bar(&all(placed)).contains(&emblem));
        let ally = format!("collections/pet/{SYNTHETIC_MARK}_2");
        let chosen = all(profile([(ALLY_KIND, ally.clone())].into()));
        assert!(on_bar(&chosen).contains(&ally));
    }

    /// `profile` with its account's all-collections switch on, for a test whose subject is not
    /// what it owns.
    fn owning_all(profile: PlayerProfile) -> PlayerProfile {
        let collected = super::super::Collected {
            all: true,
            ..profile.collected.clone()
        };
        profile.with_collected(collected)
    }

    /// The components whose bodies differ between `a` and `b`, in `a`'s order.
    fn differing(a: &EntityView<'_>, b: &EntityView<'_>) -> Vec<u64> {
        a.components()
            .iter()
            .filter(|c| b.component(c.wire()).map(ComponentView::body) != Some(c.body()))
            .map(ComponentView::wire)
            .collect()
    }

    /// A player arriving beside another (`WORLD_PLAYER_FULL_DATA`) holds the official arrivals'
    /// components in their order and sections, and the head's f7 is its class, 0x14 f2's
    /// (OBSERVED 190 arrivals, aw and na, 103-473; they also held an empty 0x33C in 77 and 0x21C
    /// in 3, and a third section of 0x00 nothing reads, none of them kept).
    #[test]
    fn an_arrival_entity_holds_the_official_component_set() {
        let players = builder_of(&[0, 6]);
        let profile = PlayerProfile::new("Zq", 6, [0.0; 3])
            .with_owned([6])
            .with_inventory(starters(&players));
        let ids = OwnIds {
            entity: 77,
            embedded: vec![300, 301, 302, 303, 304],
        };
        let blob = players.others_entity(&profile, &ids, 7).unwrap();
        let arrival = EntityView::parse(&blob).unwrap();
        let wires: Vec<u64> = OWN_COMPONENTS.iter().map(|(w, _)| *w).collect();
        assert_eq!(arrival.wires().collect::<Vec<_>>(), wires);
        assert_eq!(wires.len(), 130);
        for (wire, sections) in OWN_COMPONENTS {
            let component = arrival.component(wire).unwrap();
            assert_eq!(component.sections().len(), sections, "{wire:#x}");
        }
        let class = arrival.component(0x14).unwrap().field(2);
        assert_eq!(class, Some(Val::Int(6)));
        assert_eq!(arrival.component(look::HEAD).unwrap().field(7), class);
    }

    #[test]
    fn the_others_see_the_player_without_what_only_it_gets() {
        let players = builder();
        let profile = PlayerProfile::new("Zq Player", 0, [63.5, 91.0, 64.5])
            .facing(1.0)
            .with_health(Some(617.25))
            .with_owned([4])
            .with_inventory(starters(&players));
        let ids = OwnIds {
            entity: 77,
            embedded: vec![300, 301, 302, 303, 304],
        };
        let own_blob = players.own(&profile, &ids, 7).unwrap();
        let blob = players.others_entity(&profile, &ids, 7).unwrap();
        let own = EntityView::parse(&own_blob).unwrap();
        let others = EntityView::parse(&blob).unwrap();
        // The kind byte, the id, every component in order with its sections and their ENDs.
        assert_eq!((others.kind(), others.id()), (PLAYER_KIND, 77));
        let wires: Vec<u64> = OWN_COMPONENTS.iter().map(|(w, _)| *w).collect();
        assert_eq!(others.wires().collect::<Vec<_>>(), wires);
        for (wire, sections) in OWN_COMPONENTS {
            let component = others.component(wire).unwrap();
            assert_eq!(component.sections().len(), sections, "{wire:#x}");
            let notes = own.component(wire).unwrap().notes();
            assert_eq!(component.notes(), notes, "{wire:#x}");
        }
        // The private containers, the class progression and the health lose what only the owner
        // gets; the others are the own entity's.
        assert_eq!(differing(&own, &others), owner_only_without_collections());
        let class = others.component(0x14).unwrap();
        assert_eq!(
            (class.fields(0), class.field(2)),
            (vec![2], Some(Val::Int(0)))
        );
        let health = others.component(0x02).unwrap();
        assert_eq!(health.fields(0), [22]);
        assert_eq!(health.field(22), Some(Val::F64(617.25)));
        assert_eq!(
            own.component(0x02).unwrap().field(22),
            Some(Val::F64(1000.0))
        );
        for wire in owner_only_without_collections() {
            if PRIVATE_SLOTS.contains(&wire) {
                let fields = others.component(wire).unwrap().fields(0);
                assert!(!fields.contains(&0), "{wire:#x}");
            }
        }
        // Still there: the name and the social id, the place and the facing, the bar's
        // abilities and the held items of the public containers, built by the client from their
        // prefabs with the own entity's ids.
        let entity = others.component(0x00).unwrap();
        assert_eq!(entity.get(1, 2), Some(Val::Str("Zq Player".into())));
        assert_eq!(entity.get(1, 3), Some(Val::I64(7)));
        let transform = others.component(0x2e).unwrap();
        assert_eq!(
            transform.get(0, 0),
            Some(Val::Floats(vec![63.5, 91.0, 64.5]))
        );
        assert_eq!(
            transform.get(0, 6),
            Some(Val::Floats(protocol::yaw_quaternion(1.0).to_vec()))
        );
        let slots = slots_of(&others, 0x194);
        assert_eq!(slots.len(), BAR_SLOTS);
        assert_eq!(held(&slots[3]), Some(("abilities/jump/multi".into(), 303)));
        assert_eq!(slots_of(&others, 0x1c0), slots_of(&own, 0x1c0));
        assert_eq!(
            held(&slots_of(&others, 0x1c0)[3]),
            Some(("equipment/starterweapon_zq".into(), 9_000))
        );
        for wire in [0x196, 0x368, 0x374, 0x3aa] {
            assert_eq!(slots_of(&others, wire), slots_of(&own, wire), "{wire:#x}");
        }
        // No field of a component's own sections that only the owner gets is left.
        let schema = Schema::get();
        for component in others.components() {
            let Some(def) = schema.component(component.wire()) else {
                continue;
            };
            for section in 0..component.sections().len() {
                for num in component.fields(section) {
                    assert!(
                        !def.field(section, num).is_some_and(FieldDef::owner_only),
                        "{:#x} s{section} f{num}",
                        component.wire()
                    );
                }
            }
        }
        // Without a current health in the profile, and with one that is not a number, the others
        // see full health.
        for health in [None, Some(f64::NAN)] {
            let blob = players
                .others_entity(&profile.clone().with_health(health), &ids, 7)
                .unwrap();
            let others = EntityView::parse(&blob).unwrap();
            assert_eq!(
                others.component(0x02).unwrap().field(22),
                Some(Val::F64(1000.0))
            );
        }
    }

    #[test]
    fn a_class_change_sends_the_others_what_their_view_then_holds() {
        let profile = PlayerProfile::new("Zq", 0, [0.0, 0.0, 0.0]);
        let ids = OwnIds {
            entity: 5,
            embedded: vec![900, 901, 902, 903, 904, 905],
        };
        let players = builder();
        let switched = players.class_switch(&profile, &ids).unwrap();
        let change = players.class_change_components(&profile, &ids).unwrap();
        let blob = players.others_entity(&profile, &ids, 7).unwrap();
        let others = EntityView::parse(&blob).unwrap();
        let wires: Vec<u64> = change.iter().map(|(w, _)| *w).collect();
        assert_eq!(wires, [0x14, 0x50, 0x52, 0x178, 0x194, 0x84]);
        for ((wire, body), (_, own)) in change.iter().zip(&switched) {
            assert_eq!(body, others.component(*wire).unwrap().body(), "{wire:#x}");
            // Only the class progression loses fields: the levels, the starter flag, ownership.
            assert_eq!(body == own, *wire != 0x14, "{wire:#x}");
        }
        let class = ComponentView::parse(0x14, &change[0].1).unwrap();
        assert_eq!(
            (class.fields(0), class.field(2)),
            (vec![2], Some(Val::Int(0)))
        );
    }

    #[test]
    fn no_field_the_others_get_holds_a_nested_owner_only_field() {
        // The projection leaves out a component's own fields (the census counts no other), so it
        // relies on this: no field of a player's components that the others get holds, at any
        // depth, a nested class with an owner-only field (libretrv-entity's project.rs).
        let schema = Schema::get();
        fn holds(schema: &Schema, class: &str, seen: &mut Vec<String>) -> bool {
            if seen.iter().any(|s| s == class) {
                return false;
            }
            seen.push(class.to_owned());
            let Some(def) = schema.class(class) else {
                return false;
            };
            def.sections.iter().flatten().any(|field| {
                field.owner_only() || named(field).any(|class| holds(schema, class, seen))
            })
        }
        fn named(field: &FieldDef) -> impl Iterator<Item = &str> {
            field
                .class
                .iter()
                .chain(field.element.iter().filter_map(|e| e.class.as_ref()))
                .map(String::as_str)
        }
        let mut checked = 0;
        for (wire, _) in OWN_COMPONENTS {
            let Some(def) = schema.component(wire) else {
                continue;
            };
            for (section, fields) in def.sections.iter().enumerate() {
                for field in fields {
                    let private = section == 0 && field.num == 0 && PRIVATE_SLOTS.contains(&wire);
                    if field.owner_only() || field.never_sent() || private {
                        continue;
                    }
                    for class in named(field) {
                        checked += 1;
                        assert!(
                            !holds(schema, class, &mut Vec::new()),
                            "{wire:#x} s{section} f{}",
                            field.num
                        );
                    }
                }
            }
        }
        assert!(checked > 0);
    }

    #[test]
    fn every_class_is_seen_by_the_others_as_built() {
        // The install's classes: the others' entity of every one reads whole, differs from the
        // own one in what only the owner gets, and holds the class change's components.
        let Some(install) = install() else { return };
        let players = PlayerBuilder::load(&install, BaseStats::of(Data::builtin())).expect("loads");
        for (number, stem) in CLASS_NUMBERS {
            let profile = PlayerProfile::new("Zq", number, [63.5, 91.0, 64.5])
                .facing(2.0)
                .with_health(Some(500.0))
                .with_inventory(starters(&players));
            let ids = OwnIds {
                entity: 9,
                embedded: Vec::new(),
            };
            let own_blob = players.own(&profile, &ids, 7).unwrap();
            let blob = players
                .others_entity(&profile, &ids, 7)
                .unwrap_or_else(|e| panic!("{stem}: {e}"));
            let own = EntityView::parse(&own_blob).unwrap();
            let others = EntityView::parse(&blob).unwrap_or_else(|e| panic!("{stem}: {e}"));
            assert_eq!(others.components().len(), OWN_COMPONENTS.len(), "{stem}");
            assert_eq!(differing(&own, &others), OWNER_ONLY, "{stem}");
            assert_eq!(others.component(0x192).unwrap().body(), [0x1e], "{stem}");
            let change = players
                .class_change_components(&profile, &ids)
                .unwrap_or_else(|e| panic!("{stem}: {e}"));
            for (wire, body) in &change {
                assert_eq!(
                    body,
                    others.component(*wire).unwrap().body(),
                    "{stem} {wire:#x}"
                );
            }
        }
    }
}
