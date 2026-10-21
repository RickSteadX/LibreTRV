//! Players built by troved (PLAN.md, milestone A): each player's own entity made from the game's
//! data, troved's records and troved's rules, with no captured profile.
//!
//! The entity carries the components the official server gives an own player ([`OWN_COMPONENTS`],
//! in its order and with its section counts on the wire; OBSERVED structure of the s1b own entity).
//! Each is built with [`trove_entity::Body`], which takes only fields the client's class has in
//! the type it reads; a field left out keeps the client's constructor default (FACT,
//! docs/research/protocol-map/encoding.md section 3). The builder sets:
//!
//! | Component | Fields | Source |
//! |---|---|---|
//! | 0x2E transform | 0 position, 6 rotation | the player's place and facing |
//! | 0x50 model rig | 0 skeleton, 1 parts | the class prefab's skeleton and the skin of its level ([`trove_content::tables::class_look`], [`trove_content::tables::skin`]) |
//! | 0x52 animation player | 0 animation set | the class prefab's field 5 |
//! | 0x178 attachments | 2 the head's scale | the skin's field 2 (the head is drawn at 0x50 f3 × 0x178 f7 × f2, FACT `FUN_14026fb00`) |
//! | 0x14 class progression | 0 level per class, 2 active class, 3 starter class chosen, 4 owned per class | troved's records |
//! | 0x02 health | 22 current health, 5 current energy | full: the stats' maximum health and energy |
//! | 0x0E stats | 0 base stats | troved's base array ([`BaseStats`]) |
//! | 0x00 the entity's own fields | s1: 2 name, 3 social id | troved's records |
//! | 0x194 ability bar | 0 slots: the class's abilities up to its level, then dodge, jump, the block tool, homeworld, reviver and friend finder, each built by the client from its prefab | the class prefab's field 7 ([`trove_content::tables::ClassLook::abilities_at`]) |
//! | 0x1C0 class inventory | 0 slots: the class's starter weapon | the class prefab's field 2 |
//! | 0x192 block inventory | 0 slots: up to [`BLOCK_SLOTS`] generic blocks in stacks of [`BLOCK_STACK`] | [`trove_content::tables::generic_blocks`] |
//! | 0x84 equipment | 0 the 53 bindings from slot types to global inventory slots, 2 their flags | each item's slot type, its prefab's 0x82 field 0 |
//!
//! Every other component goes out with all its fields at the client's defaults: an END per
//! section. The head (0xDC) in particular takes the client's default head, hair and eyes (FACT,
//! symptom.md section 2). FACT behind the choices: actions need current health above zero
//! (`FUN_1408cfd90`); the HUD shows the level from 0x14 field 0 and ownership from field 4
//! (symptom.md section 4); maximum health and energy are stats 2 and 3 computed from 0x0E
//! (section 3); the class switch writes the class's skeleton into 0x50 and its animation set into
//! 0x52 (entities.md section 7); every key the player presses looks up equipment 0x84 field 0 at the
//! key's slot type and uses the item in that global inventory slot (400 + i is ability bar slot i,
//! 700 + i class inventory slot i, 200 + i block inventory slot i), and the jump needs `abilities/jump/multi` bound at slot type 40,
//! which only the authority does (player-build.md sections 1 to 3).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use tracing::error;
use trove_codec::RawMessage;
use trove_content::Install;
use trove_content::tables::{self, ClassLook, Skin};
use trove_entity::{Body, BuildError, EntityBuilder, Obj, Val};

use super::{CapturedEntryContent, EntryContext, OwnIds, PlayerProfile, WorldEntryContent};
use crate::protocol;
use crate::world::classes::CLASS_NUMBERS;

/// The components of an own player, in the official server's order, each with its section count
/// on the wire (OBSERVED, the s1b own entity; types and counts only). 0x00 is the entity's own
/// fields, not a registered component: the client reads two sections of it, the base entity's and
/// the player's (FACT, the visitor `FUN_1408d19c0`); the official server sends a third the client
/// never reads, troved does not.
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
/// The level a newly owned class starts at.
pub const START_LEVEL: i64 = 1;
/// The ability bar's slots (FACT, its constructor `FUN_140705b40`).
pub const BAR_SLOTS: usize = 60;
/// The equipment's slot types (FACT, the table at `0x141351520`).
pub const SLOT_TYPES: usize = 53;
/// The global inventory slot of ability bar slot 0, and of class inventory slot 0 (FACT,
/// `FUN_1408d5060`).
pub const BAR_BASE: i64 = 400;
/// The global inventory slot of class inventory slot 0.
pub const CLASS_INVENTORY_BASE: i64 = 700;
/// The global inventory slot of block inventory (0x192) slot 0.
pub const BLOCK_BASE: i64 = 200;
/// The generic blocks a player gets: the size of the official block inventory (OBSERVED, the s1b
/// own entity's 55 slots).
pub const BLOCK_SLOTS: usize = 55;
/// A generic block stack (the template's choice, trove-tools `genericblocks::STACK`).
pub const BLOCK_STACK: i64 = 9_999;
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

/// An item the builder places: its prefab's short path and the slot type its prefab's 0x82 field 0
/// names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Equippable {
    /// The prefab's path below `prefabs/`, without the extension.
    pub path: String,
    /// The equipment slot type it binds to, when it names one below [`SLOT_TYPES`].
    pub slot_type: Option<usize>,
}

/// troved's base stats: the 47 values of 0x0E field 0. The official array is one constant for
/// every player (OBSERVED on 90) that no install file holds, so troved chooses its own.
#[derive(Clone, PartialEq)]
pub struct BaseStats(pub [f32; STAT_COUNT]);

impl BaseStats {
    /// The client constructor's array (stats 11, 12, 24, 45 and 46 at 1, FACT `FUN_1408f5610`)
    /// with `max_health` and `max_energy`.
    #[must_use]
    pub fn new(max_health: f32, max_energy: f32) -> Self {
        let mut stats = [0.0; STAT_COUNT];
        for multiplier in [11, 12, 24, 45, 46] {
            stats[multiplier] = 1.0;
        }
        stats[MAX_HEALTH] = max_health;
        stats[MAX_ENERGY] = max_energy;
        Self(stats)
    }

    /// troved's choice, docs/research/protocol-map/player-build.md section 3: every stat the client
    /// reads for itself at a working value, the rest 0. Damage 100 each, MaxHealth 1,000,
    /// MaxEnergy 100, HealthRegen 10, EnergyRegen 50, MovementSpeed 80 (mobs use 68), one air
    /// jump, Lasermancy (stat 14, the exe's "Mining") 1,000, AttackSpeed and CooldownSpeed 100,
    /// PowerRank 100, Glide 100, and the multipliers (11, 12, 24, 27, 37, 45, 46) at 1. At
    /// Lasermancy 0 the block tool only damaged blocks and never broke one (the owner's check of
    /// 2026-10-22); 1,000 is ours, until docs/research/protocol-map/mining.md gives the formula.
    #[must_use]
    pub fn troved() -> Self {
        let mut stats = Self::new(1000.0, 100.0);
        for (stat, value) in [
            (0, 100.0),
            (1, 100.0),
            (4, 10.0),
            (5, 50.0),
            (8, 80.0),
            (9, 1.0),
            (14, 1000.0),
            (15, 100.0),
            (18, 100.0),
            (25, 100.0),
            (26, 100.0),
            (27, 1.0),
            (37, 1.0),
        ] {
            stats.0[stat] = value;
        }
        stats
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

impl fmt::Debug for BaseStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let set = self.0.iter().filter(|v| **v != 0.0).count();
        write!(f, "BaseStats({set} of {STAT_COUNT} set)")
    }
}

/// A class's body: its look, the skins it names, its abilities at the start level and its
/// starter weapon.
#[derive(Debug, Clone)]
pub struct ClassBody {
    /// The class prefab's look.
    pub look: ClassLook,
    /// The skins its levels name, by name.
    pub skins: BTreeMap<String, Skin>,
    /// Its abilities at [`START_LEVEL`], in level order.
    pub abilities: Vec<Equippable>,
    /// Its starter weapon, the first starter item.
    pub weapon: Option<Equippable>,
}

/// Why the builder cannot load.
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
}

/// Builds players' own entities (module docs).
#[derive(Debug, Clone)]
pub struct PlayerBuilder {
    classes: BTreeMap<i64, ClassBody>,
    generic: Vec<Equippable>,
    blocks: Vec<Equippable>,
    stats: BaseStats,
}

impl PlayerBuilder {
    /// The builder for the classes of [`CLASS_NUMBERS`], read from `install`, with `stats`.
    ///
    /// # Errors
    ///
    /// [`PlayerBuilderError::Content`] when a class prefab or one of its skins is missing or does
    /// not read.
    pub fn load(install: &Install, stats: BaseStats) -> Result<Self, PlayerBuilderError> {
        let equippable = |path: &str| {
            let path = path.strip_suffix(".prefab").unwrap_or(path);
            let file = format!("prefabs/{path}.binfab");
            let data = install
                .read(&file)
                .map_err(|e| PlayerBuilderError::Content {
                    path: file.clone(),
                    why: e.to_string(),
                })?;
            Ok::<_, PlayerBuilderError>(Equippable {
                path: path.to_owned(),
                slot_type: slot_type(&data),
            })
        };
        let read = |path: String| {
            install
                .read(&path)
                .map_err(|e| PlayerBuilderError::Content {
                    path: path.clone(),
                    why: e.to_string(),
                })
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
            let level = u64::try_from(START_LEVEL).unwrap_or(1);
            let abilities = look
                .abilities_at(level)
                .map(equippable)
                .collect::<Result<Vec<_>, _>>()?;
            let weapon = look
                .starter_items
                .first()
                .map(|path| equippable(path))
                .transpose()?;
            classes.insert(
                number,
                ClassBody {
                    look,
                    skins,
                    abilities,
                    weapon,
                },
            );
        }
        let generic = GENERIC_ABILITIES
            .iter()
            .map(|path| equippable(path))
            .collect::<Result<Vec<_>, _>>()?;
        let palette =
            tables::load_block_palette(install).map_err(|e| PlayerBuilderError::Content {
                path: tables::BLOCK_MAPPING_PATH.to_owned(),
                why: e.to_string(),
            })?;
        let blocks = tables::generic_blocks(&palette)
            .iter()
            .take(BLOCK_SLOTS)
            .map(|path| equippable(path))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            classes,
            generic,
            blocks,
            stats,
        })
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
        }
    }

    /// Whether global inventory slot `slot` holds one of a built player's blocks.
    #[must_use]
    pub fn holds_block(&self, slot: i64) -> bool {
        usize::try_from(slot - BLOCK_BASE).is_ok_and(|i| i < self.blocks.len())
    }

    /// The equipment component's body of a player of class `class` whose chosen block is at
    /// global slot `placeable` (none when `None` or not a block).
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the body does not fit the client's class, a bug here.
    pub fn equipment_body(
        &self,
        class: i64,
        placeable: Option<i64>,
    ) -> Result<Vec<u8>, BuildError> {
        let layout = self.layout(class, std::iter::repeat(0));
        Ok(equipment(&layout, placeable.filter(|s| self.holds_block(*s)))?.encode())
    }

    /// Where a player of class `class` holds its items, with ids from `ids`.
    fn layout<'a>(&'a self, class: i64, mut ids: impl Iterator<Item = i64>) -> Layout<'a> {
        let class = self.classes.get(&class);
        let bar = class
            .map(|c| c.abilities.as_slice())
            .unwrap_or_default()
            .iter()
            .chain(&self.generic)
            .take(BAR_SLOTS)
            .map(|item| (item, ids.next().unwrap_or(0)))
            .collect();
        let weapon = class
            .and_then(|c| c.weapon.as_ref())
            .map(|item| (item, ids.next().unwrap_or(0)));
        let blocks = self
            .blocks
            .iter()
            .map(|item| (item, ids.next().unwrap_or(0)))
            .collect();
        Layout {
            bar,
            weapon,
            blocks,
        }
    }

    /// The most entities a built player embeds: the largest class's abilities and weapon, and the
    /// generic abilities.
    #[must_use]
    pub fn max_embedded(&self) -> usize {
        let class = self
            .classes
            .values()
            .map(|c| c.abilities.len() + usize::from(c.weapon.is_some()))
            .max()
            .unwrap_or(0);
        (class + self.generic.len()).min(BAR_SLOTS + 1) + self.blocks.len()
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
        let id = i64::try_from(ids.entity).unwrap_or(i64::MAX);
        let layout = self.layout(profile.active_class, fresh_ids(ids));
        let mut by_class: BTreeMap<u64, Body> = self
            .class_bodies(profile, &layout)?
            .into_iter()
            .map(|body| (body.wire(), body))
            .collect();
        let mut entity = EntityBuilder::new(PLAYER_KIND, id);
        for (wire, sections) in OWN_COMPONENTS {
            if let Some(body) = by_class.remove(&wire) {
                entity.push(&body);
                continue;
            }
            match wire {
                0x00 => {
                    entity.push_raw(wire, entity_section(&profile.name, social_id.max(1)));
                }
                0x192 => {
                    entity.push(&block_inventory(&layout.blocks)?);
                }
                0x2e => {
                    entity.push(&transform(profile.position, profile.facing)?);
                }
                0x02 => {
                    entity.push(&self.health()?);
                }
                0x0e => {
                    let mut body = Body::new(0x0e)?;
                    body.set(
                        0,
                        Val::List(self.stats.0.iter().map(|v| Val::F32(*v)).collect()),
                    )?;
                    entity.push(&body);
                }
                _ => {
                    entity.push_raw(wire, ends(sections));
                }
            }
        }
        Ok(entity.assemble())
    }

    /// The components a class switch rewrites, for a player now in `profile.active_class`, as
    /// `(wire, body)` pairs for a `WORLD_ENTITY_UPDATE` of the own entity: the class progression,
    /// the rig, the animation set, the head's scale, the ability bar, the class inventory and the
    /// bindings. FACT: the client derives none of them from `SetClass`; the authority writes the
    /// class progression, the skeleton, the animation set, the gear and the bar (entities.md
    /// section 7, player-build.md section 2). The abilities get the ids of `ids`.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when a body does not fit the client's class, which is a bug here.
    pub fn class_switch(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
    ) -> Result<Vec<(u64, Vec<u8>)>, BuildError> {
        let layout = self.layout(profile.active_class, fresh_ids(ids));
        Ok(self
            .class_bodies(profile, &layout)?
            .iter()
            .map(|body| (body.wire(), body.encode()))
            .collect())
    }

    /// The components the player's class decides (module docs).
    fn class_bodies(
        &self,
        profile: &PlayerProfile,
        layout: &Layout<'_>,
    ) -> Result<Vec<Body>, BuildError> {
        let mut bodies = vec![class_progress(profile)?];
        if let Some(rig) = self.rig(profile.active_class)? {
            bodies.push(rig);
        }
        if let Some(class) = self.classes.get(&profile.active_class) {
            let mut animation = Body::new(0x52)?;
            animation.set(0, Val::Str(class.look.animation_set.clone()))?;
            bodies.push(animation);
            if let Some(scale) = self.skin(class).and_then(|skin| skin.head_scale) {
                let mut attachments = Body::new(0x178)?;
                attachments.set(2, Val::F32(scale))?;
                bodies.push(attachments);
            }
        }
        bodies.push(ability_bar(&layout.bar)?);
        bodies.push(class_inventory(layout.weapon)?);
        bodies.push(equipment(layout, None)?);
        Ok(bodies)
    }

    /// The skin a character of `class` wears at the start level.
    fn skin<'a>(&self, class: &'a ClassBody) -> Option<&'a Skin> {
        let level = u64::try_from(START_LEVEL).unwrap_or(1);
        class
            .look
            .skin_at(level)
            .and_then(|name| class.skins.get(name))
    }

    /// The model rig of `class` at the start level: the class's skeleton and the parts of its
    /// skin; `None` for a class the builder lacks.
    fn rig(&self, class: i64) -> Result<Option<Body>, BuildError> {
        let Some(body) = self.classes.get(&class) else {
            return Ok(None);
        };
        let level = u64::try_from(START_LEVEL).unwrap_or(1);
        let parts = body
            .look
            .skin_at(level)
            .and_then(|name| body.skins.get(name))
            .map(|skin| skin.parts.as_slice())
            .unwrap_or_default();
        let mut rig = Body::new(0x50)?;
        rig.set(0, Val::Str(body.look.skeleton.clone()))?;
        rig.set(
            1,
            Val::Map(
                parts
                    .iter()
                    .enumerate()
                    .map(|(i, part)| {
                        let mut obj = Obj::new()
                            .with(0, Val::Str(part.model.clone()))
                            .with(1, Val::Str(part.attach_point.clone()))
                            .with(2, Val::Str(part.extra.clone()))
                            .with(3, Val::F32(part.scale))
                            .with(5, Val::Bool(part.flag));
                        if !part.priorities.is_empty() {
                            let mut priorities = Obj::new();
                            for (num, value) in &part.priorities {
                                priorities.put(0, *num, Val::Int(*value));
                            }
                            obj.put(0, 6, Val::Obj(priorities));
                        }
                        (i as u64, Val::Obj(obj))
                    })
                    .collect(),
            ),
        )?;
        Ok(Some(rig))
    }

    /// Full health and energy.
    fn health(&self) -> Result<Body, BuildError> {
        let mut body = Body::new(0x02)?;
        body.set(22, Val::F64(f64::from(self.stats.max_health())))?;
        body.set(5, Val::F32(self.stats.max_energy()))?;
        Ok(body)
    }
}

/// Why a shared entry and the builder do not go together.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BuiltEntryError {
    /// The entry file carries the captured own entity (`troveps-world-entry/1`).
    #[error(
        "the entry file is a troveps-world-entry/1 file, which carries its owner's whole profile; \
         world.player: built takes the troveps-world-entry/2 file, which has none"
    )]
    NotShared,
    /// The starter class is not one the builder has.
    #[error("the starter class {0} is not one of the builder's classes")]
    UnknownStarter(i64),
}

/// A world entry from a shared entry file (`troveps-world-entry/2`) whose players troved builds
/// ([`PlayerBuilder`]): every player gets the shared messages with troved's values filled in, and
/// its own entity built for it as field 2 of its `WORLD_LOCAL_PLAYER_LOADED`. Nothing of a captured
/// profile reaches any player, so it may be served beyond loopback.
///
/// The other players are shown through troved's minimal entity for now
/// ([`WorldEntryContent::others_view`] is `None`).
pub struct BuiltEntryContent {
    shared: Arc<CapturedEntryContent>,
    players: Arc<PlayerBuilder>,
    starter_class: i64,
}

impl fmt::Debug for BuiltEntryContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BuiltEntryContent")
            .field("shared", &self.shared)
            .field("players", &self.players.classes.len())
            .field("starter_class", &self.starter_class)
            .finish()
    }
}

impl BuiltEntryContent {
    /// The entry of `shared` with players built by `players`, new ones starting in
    /// `starter_class` (a wire number).
    ///
    /// # Errors
    ///
    /// [`BuiltEntryError::NotShared`] for a `troveps-world-entry/1` file;
    /// [`BuiltEntryError::UnknownStarter`] for a class the builder lacks.
    pub fn new(
        shared: Arc<CapturedEntryContent>,
        players: Arc<PlayerBuilder>,
        starter_class: i64,
    ) -> Result<Self, BuiltEntryError> {
        if !shared.is_shared() {
            return Err(BuiltEntryError::NotShared);
        }
        if !players.classes.contains_key(&starter_class) {
            return Err(BuiltEntryError::UnknownStarter(starter_class));
        }
        Ok(Self {
            shared,
            players,
            starter_class,
        })
    }

    /// The builder.
    #[must_use]
    pub fn players(&self) -> &PlayerBuilder {
        &self.players
    }

    /// The profile of an entry troved did not fill in: no name, the starter class, standing on
    /// the spawn block.
    fn fallback(&self, entry: &EntryContext) -> PlayerProfile {
        let [x, y, z] = entry.spawn_point;
        #[allow(clippy::cast_precision_loss)]
        let position = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
        PlayerProfile::new("", self.starter_class, position)
    }
}

impl WorldEntryContent for BuiltEntryContent {
    fn map_data(&self, entry: &EntryContext) -> Vec<RawMessage> {
        self.shared.map_data(entry)
    }

    fn world_data(&self, entry: &EntryContext) -> Vec<RawMessage> {
        self.shared.world_data(entry)
    }

    fn player_loaded(&self, entry: &EntryContext) -> Vec<RawMessage> {
        let fallback;
        let profile = match &entry.profile {
            Some(profile) => profile,
            None => {
                fallback = self.fallback(entry);
                &fallback
            }
        };
        let own = self
            .players
            .own(profile, &entry.own_ids(), entry.account_id)
            .unwrap_or_else(|build| {
                // The builder's bodies are checked by its tests; this is a bug.
                error!(%build, "the player's own entity could not be built");
                Vec::new()
            });
        self.shared.player_loaded_with(entry, own)
    }

    fn highest_entity_id(&self) -> u64 {
        self.shared.highest_entity_id()
    }

    fn map_columns(&self) -> Vec<RawMessage> {
        self.shared.map_columns()
    }

    fn player_health(&self) -> Option<f64> {
        Some(f64::from(self.players.stats.max_health()))
    }

    fn starter_class(&self) -> Option<i64> {
        Some(self.starter_class)
    }

    fn embedded_entities(&self) -> usize {
        self.players.max_embedded()
    }

    fn equipment(&self, class: i64, placeable: Option<i64>) -> Option<Vec<u8>> {
        self.players
            .equipment_body(class, placeable)
            .inspect_err(|build| error!(%build, "the equipment could not be built"))
            .ok()
    }

    fn holds_block(&self, slot: i64) -> bool {
        self.players.holds_block(slot)
    }

    fn class_switch(&self, profile: &PlayerProfile, ids: &OwnIds) -> Option<Vec<(u64, Vec<u8>)>> {
        self.players
            .class_switch(profile, ids)
            .inspect_err(|build| error!(%build, "the class switch could not be built"))
            .ok()
    }

    fn builds_players(&self) -> bool {
        true
    }
}

/// The ids for a player's embedded entities: `ids.embedded`, then ids made from the entity id.
fn fresh_ids(ids: &OwnIds) -> impl Iterator<Item = i64> + '_ {
    let id = i64::try_from(ids.entity).unwrap_or(i64::MAX);
    ids.embedded
        .iter()
        .map(|id| i64::try_from(*id).unwrap_or(i64::MAX))
        .chain((1..).map(move |n| id.saturating_mul(256).saturating_add(n)))
}

/// `sections` ENDs: a body with every field at the client's default.
fn ends(sections: usize) -> Vec<u8> {
    vec![0x1e; sections]
}

/// The transform: position and facing.
fn transform(position: [f32; 3], yaw: f32) -> Result<Body, BuildError> {
    let mut body = Body::new(0x2e)?;
    body.set(0, Val::Floats(position.to_vec()))?;
    body.set(6, Val::Floats(protocol::yaw_quaternion(yaw).to_vec()))?;
    Ok(body)
}

/// The class progression: the active class, every owned class at the start level and marked
/// owned, the starter class chosen.
fn class_progress(profile: &PlayerProfile) -> Result<Body, BuildError> {
    let mut levels = vec![Val::Int(0); CLASS_COUNT];
    let mut owned = vec![Val::Int(0); CLASS_COUNT];
    for class in profile.owned_classes.iter().chain([&profile.active_class]) {
        if let Some(index) = usize::try_from(*class).ok().filter(|i| *i < CLASS_COUNT) {
            levels[index] = Val::Int(START_LEVEL);
            owned[index] = Val::Int(1);
        }
    }
    let mut body = Body::new(0x14)?;
    body.set(0, Val::List(levels))?;
    body.set(2, Val::Int(profile.active_class))?;
    body.set(3, Val::Bool(false))?;
    body.set(4, Val::List(owned))?;
    Ok(body)
}

/// The entity's own fields (type 0x00): an empty base section, then the player's section with the
/// name (field 2) and the social id (field 3, an int64 the client compares with friend lists, party
/// members and owner ids); privilege level 0 and every other field at the default (FACT,
/// player-build.md section 1).
fn entity_section(name: &str, social_id: i64) -> Vec<u8> {
    let mut out = vec![0x1e];
    // Field 2, a string (binfab nibble 8): token (2 << 4) | 8.
    out.push(0x28);
    trove_content::varint::write_uleb(name.len() as u64, &mut out);
    out.extend_from_slice(name.as_bytes());
    // Field 3, eight bytes (nibble 6): token (3 << 4) | 6.
    out.push(0x36);
    out.extend_from_slice(&social_id.to_le_bytes());
    out.push(0x1e);
    out
}

/// The slot type an item prefab names: its component 0x82's field 0 (FACT, player-build.md
/// section 2.4), when below [`SLOT_TYPES`].
fn slot_type(prefab: &[u8]) -> Option<usize> {
    let trove_content::binfab::Binfab::Entity { components, .. } =
        trove_content::binfab::parse(prefab)
    else {
        return None;
    };
    let item = components.iter().find(|c| c.kind == 0x82)?;
    let doc = item.parse();
    let value = doc.root()?.get(0)?.as_zigzag()?;
    usize::try_from(value).ok().filter(|t| *t < SLOT_TYPES)
}

/// Where a player holds its items: ability bar, class inventory and block inventory, each item
/// with its entity id.
struct Layout<'a> {
    bar: Vec<(&'a Equippable, i64)>,
    weapon: Option<(&'a Equippable, i64)>,
    blocks: Vec<(&'a Equippable, i64)>,
}

/// An inventory slot holding one of the item the client builds from `item`'s prefab with `id`.
fn slot(item: &Equippable, id: i64) -> Val {
    stack(item, id, 1)
}

/// An inventory slot holding `quantity` of the item the client builds from `item`'s prefab.
fn stack(item: &Equippable, id: i64, quantity: i64) -> Val {
    Val::Obj(
        Obj::new()
            .with(0, Val::prefab(&item.path, id))
            .with(1, Val::Int(quantity)),
    )
}

/// The block inventory: the generic blocks in full stacks.
fn block_inventory(blocks: &[(&Equippable, i64)]) -> Result<Body, BuildError> {
    let mut body = Body::new(0x192)?;
    if !blocks.is_empty() {
        body.set(
            0,
            Val::List(
                blocks
                    .iter()
                    .map(|(item, id)| stack(item, *id, BLOCK_STACK))
                    .collect(),
            ),
        )?;
    }
    Ok(body)
}

/// An empty inventory slot.
fn empty_slot() -> Val {
    Val::Obj(Obj::new().with(0, Val::Null).with(1, Val::Int(0)))
}

/// The ability bar: `bar` in its first slots, the rest of its [`BAR_SLOTS`] empty.
fn ability_bar(bar: &[(&Equippable, i64)]) -> Result<Body, BuildError> {
    let mut slots: Vec<Val> = bar.iter().map(|(item, id)| slot(item, *id)).collect();
    slots.resize_with(BAR_SLOTS, empty_slot);
    let mut body = Body::new(0x194)?;
    body.set(0, Val::List(slots))?;
    Ok(body)
}

/// The class inventory: the starter weapon in slot 0.
fn class_inventory(weapon: Option<(&Equippable, i64)>) -> Result<Body, BuildError> {
    let mut body = Body::new(0x1c0)?;
    if let Some((item, id)) = weapon {
        body.set(0, Val::List(vec![slot(item, id)]))?;
    }
    Ok(body)
}

/// The equipment: every slot type bound to the global slot of the first item of the bar and the
/// class inventory that names it, the chosen block (`placeable`) at the Placeable slot type, the
/// rest -1; all 53 flag words 0. No block is chosen until the player picks one: the official own
/// entity entered with slot type 9 at -1 (OBSERVED), and with a block bound at entry the real client
/// kept a placement cursor up outside build mode (the owner's check of 2026-10-22; INFERRED to be
/// the cause). The client only asks with `EquipItem`; the authority writes the binding
/// (FACT, `FUN_1407c13f0`, player-build.md section 2.5).
fn equipment(layout: &Layout<'_>, placeable: Option<i64>) -> Result<Body, BuildError> {
    let mut bindings = [-1i64; SLOT_TYPES];
    let placed = layout
        .bar
        .iter()
        .enumerate()
        .map(|(i, (item, _))| (*item, BAR_BASE + i as i64))
        .chain(layout.weapon.map(|(item, _)| (item, CLASS_INVENTORY_BASE)));
    for (item, global) in placed {
        if let Some(binding) = item.slot_type.and_then(|t| bindings.get_mut(t))
            && *binding == -1
        {
            *binding = global;
        }
    }
    if let Some(slot) = placeable {
        bindings[PLACEABLE_SLOT_TYPE] = slot;
    }
    let mut body = Body::new(0x84)?;
    body.set(
        0,
        Val::List(bindings.iter().map(|b| Val::Int(*b)).collect()),
    )?;
    body.set(2, Val::List(vec![Val::Int(0); SLOT_TYPES]))?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use trove_content::binfab::{self, Value};
    use trove_content::tables::SkinPart;

    use super::*;

    fn knight() -> ClassBody {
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
                },
            )]
            .into(),
            abilities: vec![
                item("abilities/zq/basic", Some(17)),
                item("abilities/zq/passive", Some(15)),
            ],
            weapon: Some(item("equipment/starterweapon_zq", Some(0))),
        }
    }

    fn item(path: &str, slot_type: Option<usize>) -> Equippable {
        Equippable {
            path: path.into(),
            slot_type,
        }
    }

    fn builder() -> PlayerBuilder {
        PlayerBuilder::from_parts(
            [(0, knight())].into(),
            vec![
                item("ability_dodge", Some(20)),
                item("abilities/jump/multi", Some(40)),
                item("ability_delete_block", Some(10)),
            ],
            vec![
                item("placeable/block/textured/stone_01", Some(9)),
                item("placeable/block/color/blue_01", Some(9)),
            ],
            BaseStats::troved(),
        )
    }

    fn component<'e>(entity: &'e binfab::Entity<&[u8]>, wire: u64) -> binfab::Document<'e> {
        let doc = binfab::parse_sections(entity.component(wire).expect("component"));
        assert!(doc.is_complete(), "{wire:#x}");
        doc
    }

    /// The user's install (`TROVE_INSTALL`, else `<workspace>/Trove/Games/Trove/Live`), if there.
    fn install() -> Option<Install> {
        let root = std::env::var_os("TROVE_INSTALL").map_or_else(
            || {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .ancestors()
                    .nth(2)
                    .map(|workspace| workspace.join("Trove/Games/Trove/Live"))
            },
            |root| Some(std::path::PathBuf::from(root)),
        )?;
        if !root.join("manifest.txt").is_file() {
            eprintln!("no Trove install at {}: skipped", root.display());
            return None;
        }
        Some(Install::open(root).expect("the install opens"))
    }

    #[test]
    fn every_class_builds_from_the_install() {
        let Some(install) = install() else { return };
        let players = PlayerBuilder::load(&install, BaseStats::troved()).expect("loads");
        for (number, stem) in CLASS_NUMBERS {
            let profile = PlayerProfile::new("Zq", number, [63.5, 91.0, 64.5]);
            let ids = OwnIds {
                entity: 9,
                embedded: Vec::new(),
            };
            let blob = players
                .own(&profile, &ids, 7)
                .unwrap_or_else(|e| panic!("{stem}: {e}"));
            // The client's rules: alive, level, body, animation (trove_entity::rules).
            assert_eq!(trove_entity::rules::check_own_player(&blob), [], "{stem}");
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
        assert_eq!(trove_entity::rules::check_own_player(&blob), []);
        // Nothing of a captured profile: the head is the client's default.
        assert_eq!(entity.component(0xdc), Some(&[0x1e][..]));
    }

    #[test]
    fn abilities_are_bound_and_the_weapon_equipped() {
        let profile = PlayerProfile::new("Zq", 0, [0.0, 0.0, 0.0]);
        let ids = OwnIds {
            entity: 5,
            embedded: vec![300, 301, 302, 303, 304, 305],
        };
        let blob = builder().own(&profile, &ids, 7).unwrap();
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
        assert_eq!(jump[22..], [0xde, 0x04]); // the fourth fresh id, 303: zigzag 606
        assert!(pointer(&slots[5]).is_none());
        // The bindings: basic 17 -> bar 0, passive 15 -> 1, dodge 20 -> 2, jump 40 -> 3, block
        // tool 10 -> 4, weapon 0 -> class inventory 0; the rest -1.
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
                (0, 700),
                (10, 404),
                (15, 401),
                (17, 400),
                (20, 402),
                (40, 403)
            ]
        );
        // The blocks: two full stacks; choosing the second binds it at the Placeable slot type.
        let blocks = component(&entity, 0x192);
        assert_eq!(blocks.root().unwrap().items(0).unwrap().len(), 2);
        let players = builder();
        assert!(players.holds_block(201) && !players.holds_block(202) && !players.holds_block(199));
        let body = players.equipment_body(0, Some(201)).unwrap();
        let doc = binfab::parse_sections(&body);
        let chosen = doc.root().unwrap().items(0).unwrap()[PLACEABLE_SLOT_TYPE].as_zigzag();
        assert_eq!(chosen, Some(201));
        let body = players.equipment_body(0, Some(450)).unwrap();
        let doc = binfab::parse_sections(&body);
        let kept = doc.root().unwrap().items(0).unwrap()[PLACEABLE_SLOT_TYPE].as_zigzag();
        assert_eq!(kept, Some(-1));
        let inventory = component(&entity, 0x1c0);
        assert_eq!(inventory.root().unwrap().items(0).unwrap().len(), 1);
        // The entity's own fields: two sections, the name and the social id.
        let own = binfab::parse_sections(entity.component(0x00).unwrap());
        assert!(own.is_complete());
        assert_eq!(own.sections.len(), 2);
        assert_eq!(own.sections[1].str(2), Some("Zq"));
        assert_eq!(own.sections[1].get(3), Some(&Value::Fixed64(7)));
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
        assert_eq!(wires, [0x14, 0x50, 0x52, 0x178, 0x194, 0x1c0, 0x84]);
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
        assert!(payload.ends_with(&[0x88, 0x0e])); // zigzag(900) = 1800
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
}
