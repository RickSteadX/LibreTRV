//! What each class ability does when used: its use component, the fields the ability engine runs,
//! and whether the engine can run all of it. Facts cite "the note",
//! docs/research/abilities-icemage.md sections 2 to 4; field numbers are the schema's.
//!
//! The abilities are those of the class bars and those swapped onto them. FACT, the install: a
//! class prefab lists its abilities per level in field 7 (each entry's f1) and by role in f11 (the
//! two actives), f12 (the passive) and f13 (the ultimate) (protocol-map/player-build.md section
//! 2.5), and in f30 the effects the class puts on its player ([`AbilityUses::class_worn`]); a
//! 0x282 effect swaps one ability for another (the ice mage's class gem swaps `basic_attack` for
//! `iceshards`). What any 0x282 under [`super::ABILITY_PREFABS`] swaps in counts
//! as an ability of each class whose bar holds what it swaps out, a superset (the ice mage gains
//! `abilities/mods_02/icemage/primaryability_aoe_ability`, which only a 0x282 names) whose
//! abilities run on the engine only when they pass the check below. Each class prefab also names
//! the passive it gives as another class's subclass (f20 level 1's f1, else f21, slot type 34,
//! `abilities/subclass/ice_mage/ice_mage`; [`super::ClassGear::subclass_item`]): those 18 are read
//! as bar items too, a lone 0x12A whose tier chooser picks a tier by the subclass's power rank
//! ([`Condition::SubclassPowerRank`]), on no class list ([`AbilityUses::subclass_passives`]).
//! Beside them, the catalog's throwers (0x72) and launchers (0x222) are use items,
//! and its gems with ability augments (0x12A) are worn items, the class gems worn from the socket.
//!
//! An ability is an item prefab; its use component says what using it does (FACT, the note's
//! sections 3.2 and 4):
//!
//! | Use | Fields read | [`UseKind`] |
//! |---|---|---|
//! | 0xBA shooter (s1) | 0 speed, 1 life, 3 cost, 5 state, 8 bullets, 10 interruptible, 13 keep shooting, 17, 18, 19 cooldown, 24 bone, 26 lead, 28 its charges | [`Shooter`] |
//! | 0x2FC fan (s1, s2) | s1 a 0xBA's, s2 0 the transforms | [`Fan`] |
//! | 0xBE charged shooter (s1) | 0 the tiers by key (0 percent, 1 bullet, 2 speed, 3 energy), 8 seconds to full, 10 cast modifiers, 11, 12 and 13 its bullets' bodies and blocks, 14 cooldown, 15 its ready effect, 16 its ready sound | [`Charged`] |
//! | 0xC8 blast leap (s1) | 4 explosion, 6 delay, 8 cost, 9 lift, 12 cast modifiers, 13 effects on its user, 15, 16 cooldown, 17 no ray, 18 | [`BlastLeap`] |
//! | 0x16E summon (s1) | 0 count, 1 range, 3 width, 4 cost, 8 armed with the weapon, 10 cooldown, 12 cast modifiers, 13 release, 14 end state, 15 height, 16 aim marker, 17 use target, 19 scale, 20 charges | [`Summon`] |
//! | 0x10E self-cast (s1) | 0 state, 2 effects, 3 cooldown, 4 its ready effect, 13 its ready sound, 7 cost, 8, 9 deferred, 10 consumes, 11, 14 weapon check, 16, 17 toggle, 18 its wait, 19, 20, 23 charges | [`SelfCast`] |
//! | 0x12A item effects (s0) | 0 the effects its wearer holds while it is equipped, a missing one skipped, 1 whether its wearer casts them; worn beside a lone 0x6C or 0x10E, which is the use | [`ItemEffects`], [`AbilityUse::worn_effects`] |
//! | 0x72 thrower (s1) | 0 projectile, 1 speed, 2 gravity, 9 consume, 10 the thrower's slow, 11 cost, 12 predicted, 16 cooldown, 20 fuel, 22, 24 and 25 masks, 26 charges | [`Thrower`] |
//! | 0x222 launcher (s1) | 1 projectile, 2 cost, 3 speed, 4 gravity, 6 cooldown, 8 bone, 11 lift, 13 repeat, 16 life, 18 mask | [`Launcher`] |
//! | 0x6C melee (s1) | 5 cost, 19 its slow, 23 cooldown, 31 debt, 32 charges; trvd's swings run the rest | [`UseKind::Melee`] |
//! | 0x1D0 fuel picker (s1) | 0 fuel type, 1 tiers, 2 cooldown, 3 | [`FuelPick`] |
//! | 0x78 dash of movement 16 = 1, a teleport (s1) | 1 hit, 4 slow, 5 cost, 24 cooldown | [`Dash`] |
//! | 0x78 dash of movement 16 = 0, a charge (s1) | 1 end hit, 3 radius, 4 slow, 5 cost, 12 path hit, 24 cooldown | [`Rush`] |
//! | 0x78 dash of movement 16 = 2, a leap (s1) | 1 end hit, 3 radius, 4 slow, 5 cost, 20 speed, 21 rise, 24 cooldown, 28 carry | [`UseKind::Leap`] |
//! | 0xE6 blink (s1) | 0 distance, 1 cost, 6 cooldown, 7 and 8 its VFX and sound, 9 to 12 (unread when set), 13 the 3-D aim | [`Blink`] |
//! | 0x27C grapple (s1) | 0 hook speed, 1 hook life, 2 attached cost, 9 cooldown, 15 time unattached, 17 pull speed, 30 hook, 33 pay at any energy, 34 and 35 a miss's cooldown; 13, 14, 28, 29 and 32 (unread when set), 7 (unread when 0) | [`Grapple`] |
//! | 0x14E animated use (s1) | 0 state, 3 cost, 5 cooldown, 6 and 7 its VFX and sound; 4 (unread when set) | [`Animated`] |
//! | 0x184 channel, held (s1) | 0 state, 3 bone, 7 period, 14 its user's mods, 15 shape, 17 cooldown, 22 heal, 23 health a tick, 24 start event, 25 most | [`ChannelUse`] |
//! | 0x198 familiar breath (s1) | 0 the tiers by key (0 the fuel needed, 3 shot, 6 speed), 5 the familiar's bone, 6 health cost, 7 fuel type, 8 spend | [`Breath`] |
//! | 0x9A familiar (s0) | 0 its NPC | [`AbilityUse::familiar`] |
//! | any other | its number alone | [`UseKind::Other`] |
//!
//! A 0x144 (s1: 0 the slot type it plays, 1 its own cooldown, [`AbilityUse::pick_cooldown`])
//! makes the item a picker ([`AbilityUses::picker`]): beside a 0x12A that wears a 0x224, the
//! weapon sets its variant; a bare one plays its prefab's. A 0x1D0 plays one of its tier items by
//! its holder's fuel, each on its class's list after it.
//!
//! A flask ([`FLASK_PREFABS`]) is a 0x10E that consumes (f10) beside its charges 0x174
//! ([`ItemCharges`]) and its worn 0x12A; its use alone is judged ([`AbilityUses::drinkable`]).
//!
//! Beside its use an ability may carry a prefab spawner 0x146 ([`super::Spawner`]), an entity
//! finder 0x1B0 ([`super::Finder`]) and named modifiers 0x382 ([`NamedModifier`]). FACT, the
//! note's section 3.5: 0x10E reads its cost f7 through the one named `useCost` and its cooldown
//! f3 through `cooldown` (`FUN_1407b7520`): (base + add) × mul × mul, or an override value
//! ([`SelfCast::cost_with`], [`SelfCast::cooldown_with`]; which op is which is INFERRED), as 0x72
//! does its f11 and f16 (`FUN_1407a98b0`, `FUN_1407a9b70`); 0x16E and 0xBA pass their raw fields. What it reaches ([`AbilityUse::reaches`], then
//! [`super::Prefabs`]): the shooter's bullets, a breath's shots, the spawner's prefab, the
//! self-cast's effects, the item effects and its hits' f16 and f20; a 0x12E slot swap names slot
//! types and adds none.
//!
//! [`AbilityUses::engine_ready`]: the engine runs an ability only when it can run all of it
//! ([`Readiness::is_ready`]): its use is one it runs ([`RUN_USES`]); every component kind of the
//! item and its chain is in [`RUN`], [`IGNORED`] or [`PASSIVE`] (each entry gives its reason), but
//! the item's own requirements ([`REQUIREMENTS_COMPONENT`]); the chain names no missing or unparsed
//! prefab, but a missing one only 0x5C lists name ([`Readiness::skipped`]), each finder and
//! explosion has a shape, its finders', inline effects', 0x11A places', brains', brain uses' and
//! conditions' classes are ones it runs ([`FINDER_CLASSES`], [`INLINE_EFFECT_CLASSES`],
//! [`SPAWN_PLACES`], [`BRAIN_CLASSES`], [`BRAIN_USES`], [`NEVER_HOLDING`]; a chain stops at what
//! [`OUT_OF_SCOPE_TAGS`] gate), no prefab holds a field it does not run ([`Readiness::unread`]), a
//! thrower's client predicts its throw (f12) without f22 (UNKNOWN), fuel or a mask in f25
//! ([`Thrower::runs_all`]), a launcher has no cost or mask ([`Launcher::runs_all`]), a melee use
//! reaches only its own hit's f16 and f20, which its strike puts on, and a fan's
//! transforms are yaws and identities ([`Fan::unread`]), as are a multishot's rows'. A mob's brain
//! ability runs as its use when it swings whole ([`Readiness::of_brain_use`]). A creature a zone spawn bears is a mob of its
//! own, judged at its birth, so a chain stops there ([`Prefabs::reach`]).

use std::collections::{BTreeMap, BTreeSet};

use super::catalog::{float, strings, text};
use super::effects::{
    BEHAVIOUR_HOST, BRAIN, CREATURE, Fetched, HEALTH, NPC_ZONE, boolean, double, hits_of, paths,
    prefab_key, whole, wholes,
};
use super::{
    ABILITY_PREFABS, Behaviour, CLASS_DIR, Condition, DASH_COMPONENT, DamageParameters,
    EffectDetail, EquipmentAbility, Finder, GRAPH_MODE, ItemCatalog, MeleeVolume, Modifier,
    NAMED_MODE, Prefab, Prefabs, Requirements, Sequence, Spawner, SwingPath,
};
use crate::binfab::{self, Object, Value};
use crate::{Error, Install};

/// The shooter (index 93; FACT `FUN_14078ecd0`, `FUN_14078df20`, the note's section 4.1).
pub const SHOOTER_USE: u64 = super::SHOOTER_COMPONENT;
/// The fan, a 0xBA by another name (index 382; FACT `FUN_140697970`, `FUN_140697cf0`).
pub const FAN_USE: u64 = 0x2FC;
/// The multishot shooter, a 0xBA whose shot fires the row of bullets its fuel picks (index 1008;
/// FACT `FUN_14067e4f0`, `FUN_14067e720`; [`Multishot`]).
pub const MULTISHOT_USE: u64 = 0x7E0;
/// The charged shooter (index 95; FACT `FUN_140643850`, `FUN_140642460`; [`Charged`]).
pub const CHARGED_USE: u64 = 0xBE;
/// The blast leap (index 100; FACT `FUN_14061ed30`, `FUN_14061f7b0`; [`BlastLeap`]).
pub const BLAST_LEAP_USE: u64 = 0xC8;
/// The summon (index 183; FACT `FUN_14079f120`, `FUN_14079f270`, the note's section 4.2).
pub const SUMMON_USE: u64 = 0x16E;
/// The self-cast (index 135; FACT `FUN_140742d50`, `FUN_1407428b0`, the note's sections 4.3 and
/// 4.4).
pub const SELF_CAST_USE: u64 = 0x10E;
/// The item effects (index 149; FACT `FUN_1406cf9b0`, `FUN_1406cfa10`, the note's section 4.5).
pub const ITEM_EFFECTS_USE: u64 = super::AUGMENT_COMPONENT;
/// The thrower (index 57; FACT `FUN_1407aad80`, `FUN_1407a9b70`).
pub const THROWER_USE: u64 = 0x72;
/// The charged throw, a 0x72 with tiers (index 380; FACT `FUN_14063be40`, `FUN_14063c930`;
/// [`ThrowCharge`]).
pub const CHARGED_THROW_USE: u64 = 0x2F8;
/// A fishing net's throw (index 1020): a 0x72 with its explosion in s2, read as one (FACT its s1
/// fields and defaults are the 0x72's, its shared class 0x50 bytes longer, and it takes the same
/// `SetAimDirectionAndFire`; INFERRED that it throws as a 0x72; `crate::tables::fishing`'s nets).
pub const NET_USE: u64 = super::NET_COMPONENT;
/// The familiar on a bar's slot (FACT `FUN_140753be0`, s0 f0 its NPC prefab).
pub const FAMILIAR_USE: u64 = 0x9A;
/// The fuel picker (index 232; FACT `FUN_1406dce90`, `FUN_1406dcce0`; [`FuelPick`]).
pub const FUEL_PICK_USE: u64 = 0x1D0;
/// The launcher of a conveyance's weapon (index 273; FACT `FUN_14065afd0`, `FUN_140659d10`).
pub const LAUNCHER_USE: u64 = 0x222;
/// The timed state, an NPC's use alone (FACT, the install: 87 prefabs; [`TimedUse`]).
pub const TIMED_USE: u64 = 0x164;
/// The ally revive (`ability_reviver`; index 193), a timed use of the 0x164's own s1 (FACT its
/// base `FUN_14063a650`; [`super::Prefab::revive_channel`]).
pub const REVIVER_USE: u64 = 0x182;
/// The channel, a mob's use or a player's held one (FACT `FUN_1406d8fe0`; [`ChannelUse`]).
pub const CHANNEL_USE: u64 = 0x184;
/// The familiar breath (index 204; FACT `FUN_140658dc0`, `FUN_140658390`; [`Breath`]).
pub const BREATH_USE: u64 = 0x198;
/// The blink (index 115; FACT `FUN_1407a3760`, `FUN_1407a4990`; [`Blink`]).
pub const BLINK_USE: u64 = 0xE6;
/// The grapple (index 318; FACT `FUN_1406e0ef0`, `FUN_1406e26e0`, `FUN_1406e40d0`; [`Grapple`]).
pub const GRAPPLE_USE: u64 = 0x27C;
/// The animated use, the dodge's and the Vanguardian's leap and charge (index 167; FACT
/// `FUN_140672ef0`, `FUN_140672b70`; [`Animated`]).
pub const ANIMATED_USE: u64 = 0x14E;
/// The item charges (index 186; FACT `FUN_140732d30`): the count of an
/// item fed by a fuel pool, the flasks' charges ([`ItemCharges`]).
pub const ITEM_CHARGES_COMPONENT: u64 = 0x174;
/// The prefabs of the collectables whose 0x10E or 0x12A the engine runs: the 23 flasks and their 26
/// emblems, each of the 49 holding one or both (FACT, the install; no other prefab holds a 0x10E
/// beside a 0x12A).
pub const FLASK_PREFABS: &str = "prefabs/collections/flask/";
/// The prefabs of the allies, whose chosen one wears its 0x12A list while it is on its player's
/// bar at [`ALLY_SLOT_TYPE`] (FACT, the install: 351 of the 475 install's ally collectables list
/// effects there, 295 of them only effects the engine runs, `passive_cooldown_reduction_low` and
/// `proc_dragon_spawner` on every dragonling; OBSERVED, the goldens' 0x102 told
/// `proc_dragon_spawner`, `enemydeath_heal` and three more of them on their players). Their NPCs,
/// `<name>_npc` beside them, hold no 0x12A.
pub const ALLY_PREFABS: &str = "prefabs/collections/pet/";
/// The bar slot type of an ally, its 0x82 f0 `Pet` (FACT, the install).
pub const ALLY_SLOT_TYPE: i64 = 11;
/// The equipment, whose banners and a few others hold a 0x12A worn while equipped (FACT, the 475
/// install: 236 banners, 4 more pieces; [`AbilityUses::gear`]).
const GEAR_PREFABS: &str = "equipment/";
/// The Geode suit's modules (FACT, the install's `prefabs/abilities/discovery`).
const DISCOVERY_PREFABS: &str = "abilities/discovery/";
/// The item's named modifiers (index 449; the schema: a map of `UpgradableModData`).
pub const NAMED_MODIFIERS_COMPONENT: u64 = 0x382;
/// The interaction requirements (index 239). An item's own are left out of its readiness: the
/// client checks them before it sends the use (FACT `FUN_1407641a0` → `FUN_1407354b0`,
/// docs/research/w1-world-change-and-atlas.md section 3.3), and trvd tests them again at its
/// begin when it reads them all ([`AbilityUse::requirements`]). In a prefab of its chain the effect
/// store checks them ([`RUN`]).
pub const REQUIREMENTS_COMPONENT: u64 = 0x1DE;

/// The components an ability item carries beside its use (FACT, the install: each of the ice
/// mage's abilities has its own sections 0x0, the identity 0x62 and the equippable 0x82, all but
/// the passive the item 0x68), with the use's companions 0x146, 0x1B0 and 0x382. The first other
/// component that is not [`PASSIVE`] is its use.
pub const ITEM_COMPONENTS: [u64; 7] = [
    0x0,
    super::IDENTITY_COMPONENT,
    0x68,
    0x82,
    super::SPAWNER_COMPONENT,
    super::FINDER_COMPONENT,
    NAMED_MODIFIERS_COMPONENT,
];

/// The uses the ability engine begins (ours; it grows with each class). An ability whose use is
/// none of them is not engine-ready, whatever its chain. Melee 0x6C, teleport, charge and leap
/// 0x78, charged 0xBE, channel 0x184, breath 0x198, multishot 0x7E0, blink 0xE6, grapple 0x27C and
/// animated 0x14E are uses alone, not in [`RUN`]: further down a chain those kinds are a minion's
/// or another movement's, which `walker_uses` reads apart.
pub const RUN_USES: [u64; 22] = [
    NET_USE,
    SHOOTER_USE,
    FAN_USE,
    SUMMON_USE,
    SELF_CAST_USE,
    ITEM_EFFECTS_USE,
    THROWER_USE,
    LAUNCHER_USE,
    super::MELEE_COMPONENT,
    FAMILIAR_USE,
    super::VARIANT_COMPONENT,
    FUEL_PICK_USE,
    DASH_COMPONENT,
    CHARGED_USE,
    BLAST_LEAP_USE,
    CHANNEL_USE,
    BREATH_USE,
    MULTISHOT_USE,
    BLINK_USE,
    GRAPPLE_USE,
    ANIMATED_USE,
    CHARGED_THROW_USE,
];

/// The kinds the ability engine runs (ours; it grows with each class): the uses of [`RUN_USES`],
/// their companions, the effects, the ability entities and a minion's kinds ([`MINION_KINDS`]).
pub const RUN: [u64; 96] = [
    NET_USE,
    // A net's explosion asks the fishing for its catch (`libretrv_world::nets`).
    super::NET_CATCH_COMPONENT,
    SHOOTER_USE,
    // A mob's spawn pattern ([`SpawnPattern`]).
    PATTERN_USE,
    FAN_USE,
    SUMMON_USE,
    SELF_CAST_USE,
    ITEM_EFFECTS_USE,
    // Read where a use consumes (`libretrv_world::flask`).
    ITEM_CHARGES_COMPONENT,
    super::USE_SLOT_COMPONENT,
    THROWER_USE,
    LAUNCHER_USE,
    super::FINDER_COMPONENT,
    super::STAT_EFFECT_COMPONENT,
    super::SHIELD_EFFECT_COMPONENT,
    super::STUN_COMPONENT,
    super::RANDOM_EFFECT_COMPONENT,
    super::RANDOM_LISTENER_COMPONENT,
    super::USE_TRIGGER_COMPONENT,
    super::PLAYER_EVENT_COMPONENT,
    super::FORCED_USE_COMPONENT,
    super::REFLECT_COMPONENT,
    // A hit its holder deals reads it (`libretrv_world::combat`).
    super::CRIT_ON_TAGS_COMPONENT,
    super::DROP_COMPONENT,
    super::DROP_TABLE_COMPONENT,
    super::PICKUP_COMPONENT,
    super::RESIZE_COMPONENT,
    super::DAMAGE_OVER_TIME_COMPONENT,
    super::APPLY_EFFECTS_COMPONENT,
    super::INTERCEPT_COMPONENT,
    super::SPAWN_PREFABS_COMPONENT,
    super::BARE_EFFECT_COMPONENT,
    super::PROJECTILE_COMPONENT,
    super::RETURNER_COMPONENT,
    super::EXPLOSION_COMPONENT,
    super::BEAM_COMPONENT,
    super::AREA_EFFECT_COMPONENT,
    super::TIMED_REMOVAL_COMPONENT,
    super::AT_SPAWN_COMPONENT,
    super::SPAWNER_COMPONENT,
    super::TRANSFORM_COMPONENT,
    super::HEAL_COMPONENT,
    super::PERIODIC_COMPONENT,
    REQUIREMENTS_COMPONENT,
    super::SET_REMOVAL_COMPONENT,
    super::TRIGGER_COMPONENT,
    super::PULSE_COMPONENT,
    HEALTH,
    BRAIN,
    BEHAVIOUR_HOST,
    super::AREA_CAP_COMPONENT,
    super::SCALE_COMPONENT,
    super::ANIMATION_COMPONENT,
    super::TEXT_KEYS_COMPONENT,
    super::PLAYER_KEYS_COMPONENT,
    super::BRAIN_USE_COMPONENT,
    super::SWAP_COMPONENT,
    super::VARIANT_COMPONENT,
    super::EQUIPMENT_ABILITY_COMPONENT,
    super::COOLDOWN_CHANGE_COMPONENT,
    super::SLOT_HIDE_COMPONENT,
    super::HOLDER_HIDE_COMPONENT,
    FAMILIAR_USE,
    super::PULL_COMPONENT,
    super::DAMAGE_MODIFIER_COMPONENT,
    super::SHAPED_HIT_COMPONENT,
    super::FUEL_CHANGE_COMPONENT,
    super::SLOT_SWAP_COMPONENT,
    FUEL_PICK_USE,
    super::FUEL_TIERS_COMPONENT,
    super::RENEW_COMPONENT,
    super::SLOW_FALL_COMPONENT,
    super::REMOVE_COMPONENT,
    super::SPONGE_COMPONENT,
    super::POLYMORPH_COMPONENT,
    super::DRAIN_COMPONENT,
    super::HIT_OVERRIDE_COMPONENT,
    super::TAUNT_COMPONENT,
    super::REDIRECT_COMPONENT,
    super::ABSORB_COMPONENT,
    super::FUEL_POOLS_COMPONENT,
    super::FUEL_UPGRADES_COMPONENT,
    super::LEECH_COMPONENT,
    super::SLOT_COOLDOWN_COMPONENT,
    super::IMMUNITY_COMPONENT,
    super::TRANSMUTE_COMPONENT,
    super::JUMP_TRIGGER_COMPONENT,
    super::RIDE_TRIGGER_COMPONENT,
    super::BLOCK_TRIGGER_COMPONENT,
    super::ENERGY_SET_COMPONENT,
    super::AURA_COMPONENT,
    super::COOLDOWN_WATCH_COMPONENT,
    super::SAVE_BLOCK_COMPONENT,
    super::parts::PARTS_COMPONENT,
    super::NO_RIDE_COMPONENT,
    // The Origin Portal Potion's portal (libretrv-world's `town_portal`).
    super::TOWN_PORTAL_COMPONENT,
];

/// Behaviour the engine leaves out on purpose, each with its reason (ours): an ability that
/// reaches one runs without it.
pub const IGNORED: [(u64, &str); 1] = [(
    0x1F4,
    "the block converter (Ice Crash turns lava to water for a short time, FACT its description; \
     the note's section 2.1): ours, not run yet",
)];

/// Components with no behaviour for the server, each with why and its mark (their data is read
/// where the engine needs it). An ability that reaches one runs; the census reports which ready
/// abilities rest on an INFERRED reason.
pub const PASSIVE: [(u64, &str); 43] = [
    (
        0x0,
        "the entity's own sections: its prefab path and two constants (FACT, the schema)",
    ),
    (
        super::IDENTITY_COMPONENT,
        "the item's identity: name, icon, rarity (FACT, tables::ItemDef)",
    ),
    (
        0x68,
        "the item's flags for the inventory and the bar (FACT, protocol-map/components.md)",
    ),
    (
        0x82,
        "the equippable: the slot type the bar builder binds (FACT, tables::Equip)",
    ),
    (
        0x0C,
        "the team: trvd writes the caster's ids and team in each spawn it sends (ours, plan \
         step 7)",
    ),
    (
        super::MODEL_COMPONENT,
        "the model: the client draws its blueprint at its scale (FACT `FUN_14020e0b0`); trvd \
         sends both in the spawn",
    ),
    (
        0x314,
        "named effects the uses (a launcher's shot among them) play where the holder is the \
         client's own player alone (FACT `FUN_1408377c0`, `FUN_1408378f0`: role 1)",
    ),
    (
        super::TAGS_COMPONENT,
        "the tags: data the authority's checks read (FACT `FUN_1407a2390`, `FUN_1407a2200`), \
         read into tables::Prefab::tags",
    ),
    (
        0x1E8,
        "the material flags (`frozen`) the client draws the holder with (FACT, the schema's \
         `MaterialFlag`, `ColorProperty`)",
    ),
    (
        0x210,
        "an owner check at its holder's birth (FACT `FUN_140735cb0`), which trvd runs on a \
         mob-owned or player-owned one, and with a class after it too (tables::OwnerCheck); \
         the shield's code `FUN_14078c120` \
         does not read it",
    ),
    (
        0x178,
        "attached parts and effect mappings the client draws (FACT, protocol-map/components.md)",
    ),
    (
        0x28,
        "the shot's predicted flag (FACT, the note's section 3.7), which trvd sends true in a \
         player's bullet (ours)",
    ),
    (
        0x16A,
        "attachment effects the client draws on the holder (INFERRED from its nested \
         `AttachmentVFX` and `ParticleRenderPriorities`, FACT the exe's type names)",
    ),
    (
        0x2C,
        "a particle effect the client plays on entering and leaving the world (FACT \
         `FUN_1402622b0`, `FUN_1402624f0`)",
    ),
    (
        0x12,
        "a sound emitter the client plays (FACT `FUN_140299f40`)",
    ),
    (0x60, "no fields (FACT, protocol-map/components.md)"),
    (
        0x16C,
        "a spin the client draws: INFERRED, `FUN_14079a9c0` beside its constructor `0x14079a7d0` \
         turns the transform about an axis with the clock and runs only off the authority \
         (`FUN_1408c3760`)",
    ),
    (
        0x52,
        "the animation player, empty in an ability entity (FACT, the schema)",
    ),
    (
        0x0A,
        "the rigid body, kinematic (f3 1) in the ice mage's impact entity: its transform drives it \
         (FACT, protocol-map/components.md); trvd runs no physics for ability entities",
    ),
    (
        0x0E,
        "the stats of an ability entity: the neutral 0 and 1 in the prefab (FACT, the install), \
         the caster's in its spawn (OBSERVED, the note's section 4.2; 0x11A f17, 0x146 f7), \
         which trvd fills (ours)",
    ),
    (
        0x102,
        "the effects holder, empty in a prefab (FACT, the install): the engine's effect store \
         holds what it would (ours) and trvd sends the maps",
    ),
    (
        0xB8,
        "footstep and landing sounds the client plays (FACT `FUN_140275850`)",
    ),
    (
        0x1CA,
        "the sound and particle mappings the client plays (FACT `costume.rs`, trvd; OBSERVED, \
         a creature's own holds one sound)",
    ),
    (
        0x40,
        "death visuals the client plays (FACT `FUN_140240470`, `PlayDyingEffects`)",
    ),
    (
        0x2B6,
        "the client's `hostile` model tag (FACT, its client class `FUN_140252230`)",
    ),
    (0x2B8, "no fields (FACT, its visitor is empty)"),
    (0x190, "no fields (FACT, protocol-map/components.md)"),
    (
        0x268,
        "no fields: the receiver of `QueueCombatText` and `OpenPortal` (FACT, \
         protocol-map/components.md), which trvd sends itself",
    ),
    (
        0x16,
        "a creature's ability slots, empty in a minion's prefab (FACT, the install): trvd \
         writes its brain's item in slot 0 of its birth (ours)",
    ),
    (
        0x22,
        "a character's motion, which the client applies (FACT, protocol-map/components.md): \
         trvd stands a minion on the ground at its birth and moves it no more (ours)",
    ),
    (
        0x26,
        "where a character stands, its fall's start (FACT, protocol-map/components.md): trvd \
         sends it in a minion's activation (ours) and runs no fall",
    ),
    (
        0x2A,
        "the bounds size the client draws with (FACT, protocol-map/components.md), which trvd \
         sends grown with a minion's 0x2BC (ours)",
    ),
    (
        0x50,
        "the model rig the client draws (FACT, protocol-map/components.md); f0 names the \
         skeleton whose bone a minion shoots from (tables::CreatureShots)",
    ),
    (
        0x58,
        "the movement and emote animations the client picks (FACT, protocol-map/components.md), \
         its state sent in a minion's activation (ours)",
    ),
    (
        0x6A,
        "no fields: a character's aim and shot generator, whose RPCs come from a player's client \
         alone (FACT, protocol-map/components.md)",
    ),
    (
        0x112,
        "a character's cooldowns the hotbar shows (FACT, protocol-map/components.md): a minion \
         has no hotbar, and its brain keeps its own action time (ours)",
    ),
    (
        0x14C,
        "a VFX the effect base plays with no role check (FACT `FUN_1406c1760`, \
         `FUN_1406c1cf0`: the lasher aura's spin on `VFX_head`), on the client",
    ),
    (
        0x262,
        "an array, empty on most minions and [5] on a phoenix's and a fairy's (FACT, the install), \
         that the emote and effect code reads (FACT `FUN_140777150`, `FUN_140775460`); its \
         meaning UNKNOWN, the client's from the prefab (INFERRED)",
    ),
    (
        0x2D2,
        "a gem's tier, colours, class and rolls, which the socket's check and the gem stats \
         read (FACT `FUN_140691180`, `FUN_140690ef0`; tables::Gem)",
    ),
    (
        super::ATTACHED_COMPONENT,
        "the client places it on the owner's bone every frame; trvd sends it nothing after its \
         birth (FACT `FUN_1406d3080`; OBSERVED)",
    ),
    (
        super::REMOVABLE_COMPONENT,
        "an effect entity's own component, empty (FACT, its visitor is empty): with its base f22 \
         its player may end the effect (`UserRequestRemoveEffect`, FACT `FUN_1406bd780`), which \
         trvd serves (`Prefab::removable`)",
    ),
    (
        0x154,
        "a copy of its owner's look each client makes from 0x0C f0 at its start, with no role \
         check (FACT `FUN_140673380`), so trvd sends none",
    ),
    (
        super::ENERGY_VFX_COMPONENT,
        "the energy VFX, whose tiers the client draws from the energy it is told; the authority \
         runs its s1.f0 alone (FACT `FUN_1405d72b0`, `FUN_1405d7500`), so one with an f0 is \
         unread",
    ),
];

/// The finder classes the engine runs, named whatever their case ([`finder_class`]). The source
/// `Chunk`, the filters `Hostile`, `Hurtable`, `Friendly`, `IsOwner`, the set `SetAll` and the
/// sorts `Random`, `None` are FACT (the ice mage's, the knight's and the boomerang catches' finders
/// in the install); `Physics` and `HasTag` run only where they run whole
/// ([`super::Finder::unrun`]).
pub const FINDER_CLASSES: [&str; 15] = [
    "Chunk",
    "Physics",
    "SetAll",
    "Hostile",
    "Hurtable",
    "Friendly",
    "IsOwner",
    "Random",
    "None",
    "HasTag",
    "preventfiltertag",
    "SetAny",
    "EntityType",
    "hostilevalidtarget",
    "HasComponent",
];

/// The [`FINDER_CLASSES`] entry `name` names, its case aside: the exe registers its finder and
/// filter classes in lower case alone, where the install mixes `Chunk` and `chunk` (FACT strings;
/// INFERRED that the factory folds case).
#[must_use]
pub fn finder_class(name: &str) -> Option<&'static str> {
    (FINDER_CLASSES.iter().copied()).find(|class| class.eq_ignore_ascii_case(name))
}

/// The conditions' classes a chain may hold though the engine does not read them, each with its
/// reason: [`Condition::Other`] never holds (ours), which is right while their roots are out of
/// scope.
pub const NEVER_HOLDING: [(&str, &str); 1] = [(
    "activeclass",
    "the prestige roots' gate: they are out of scope",
)];

/// The tags only an out-of-scope root gives, each with its reason: a prefab whose 0x1DE asks for
/// one is never applied, so a chain stops at it ([`Prefab::out_of_scope`], [`Prefabs::reach`]).
pub const OUT_OF_SCOPE_TAGS: [(&str, &str); 1] = [(
    "mods02_primaryability_nova",
    "the Dracolyte's prestige ring gives it (Spit Fire's nova); prestige is out of scope",
)];

/// The inline effect classes of 0x140 the engine runs: `spawneffectseffect`, a 0x5C with its own
/// flags (INFERRED from its fields, the note's section 4.2), and those its chains inline.
pub const INLINE_EFFECT_CLASSES: [&str; 8] = [
    "spawneffectseffect",
    "combateventeffectspawner",
    "periodiceffectspawner",
    "aoeeffectspawner",
    "onetimeeffectspawner",
    "spawnrandomeffect",
    REDIRECT_AGGRO_EFFECT,
    super::GRAPPLE_ATTACHED_EFFECT,
];

/// The inline class of 0x140 that makes its creature a lure ([`super::Prefab::lures`]): at its
/// start, mobs on the holder's owner take it as their target (FACT `FUN_140732310`).
pub const REDIRECT_AGGRO_EFFECT: &str = "redirectaggroeffect";

/// The inline class of 0x140 the engine runs on a creature a mob's ranked impact bears alone, at
/// its birth: `spawnprefabeffect`, an inline 0x11A (INFERRED from its fields). On every other holder it stays unread.
pub const RANKED_INLINE_CLASS: &str = "spawnprefabeffect";

/// The places of 0x11A the engine runs, ASCII case ignored, a `ThrowTarget` where it runs
/// ([`super::ThrowTarget::runs`]) and a `Target` off a player's chain ([`Readiness::of`]).
pub const SPAWN_PLACES: [&str; 8] = [
    super::BASIC,
    super::RANDOM_VELOCITY,
    super::RING,
    super::BONE,
    super::THROW_TARGET,
    super::ARC,
    super::TARGET,
    super::RANDOM_IN_RADIUS,
];

/// The minion brain classes (0xDE f0) the engine runs, ASCII case ignored: the gatling's
/// `turret`, the `immobile` of the lasher, the bloom and the flask's decoy, which does nothing, and the walkers' `meleeBasic` and `minionMelee`, the flask's floating eyes' `throwerBasic` and the Tomb Raiser's
/// pet3's `minionShooter`.
pub const BRAIN_CLASSES: [&str; 6] = [
    "turret",
    "immobile",
    "meleeBasic",
    "minionMelee",
    super::Behaviour::THROWER,
    super::Behaviour::MINION_SHOOTER,
];

/// The 0x11E classes the engine runs, ASCII case ignored (FACT, the install's two `NoTarget` are
/// the Spike Walkers' rolls); `Throw` where it runs ([`super::Prefab::throws`]), `finder` gated
/// ([`super::Prefab::gate_finder`]).
pub const BRAIN_USES: [&str; 5] = ["Shoot", AREA_PHYSICS, "NoTarget", "Throw", "finder"];

/// The 0x11E class of a walker's swing: its 0x6C's shape, at hostile targets (FACT, the install).
/// On any other prefab the engine does not run it.
const AREA_PHYSICS: &str = "AreaPhysics";

/// What `ability` puts on its own player: its self-cast's effects, but through a finder of foes,
/// and its worn ones (a flask's beside its drink).
fn own_effects(ability: &AbilityUse) -> Vec<&str> {
    let cast = match &ability.kind {
        UseKind::SelfCast(cast) if !ability.finder.as_ref().is_some_and(finds_foes) => {
            &cast.effects[..]
        }
        _ => &[],
    };
    let worn = ability
        .worn_effects()
        .map_or(&[][..], |worn| &worn.effects[..]);
    cast.iter().chain(worn).map(String::as_str).collect()
}

/// What `roots` put on their own holder: themselves and on, through a held or a passing 0x5C's
/// list but to its owner, a fuel tiers' tiers and a trigger's effect on its holder (ours).
fn on_holder<'a>(roots: Vec<&'a str>, effects: &'a Prefabs) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut queue = roots;
    while let Some(path) = queue.pop() {
        let Some(prefab) = effects.get(path) else {
            continue;
        };
        if !seen.insert(prefab.path.as_str()) {
            continue;
        }
        for detail in prefab.effect.iter().map(|effect| &effect.detail) {
            match detail {
                EffectDetail::Apply(list) if !list.to_owner => {
                    queue.extend(list.effects.iter().map(String::as_str));
                }
                EffectDetail::FuelTiers(tiers) => {
                    let put = tiers.tiers.iter().flat_map(|(_, put)| put);
                    queue.extend(put.map(String::as_str));
                }
                EffectDetail::Trigger(trigger) if trigger.on_holder => {
                    queue.push(trigger.applies.effect.as_str());
                }
                _ => {}
            }
        }
    }
    seen
}

/// What a 0x108 of `reached` whose finder finds allies ([`Finder::finds_allies`]) puts on them: its
/// effect and on, through a 0x5C's list but to its owner and a random pick's entries; the engine
/// tells an ally's resize as a mob's (ours: Ally Up's).
fn on_allies<'a>(reached: &[&'a Prefab], effects: &'a Prefabs) -> BTreeSet<&'a str> {
    let finds = |prefab: &&&Prefab| prefab.finder.as_ref().is_some_and(|f| f.finds_allies());
    let mut queue: Vec<&str> = (reached.iter().filter(finds))
        .filter_map(
            |prefab| match prefab.effect.as_ref().map(|effect| &effect.detail) {
                Some(EffectDetail::Pulse(pulse)) => Some(pulse.applies.effect.as_str()),
                _ => None,
            },
        )
        .collect();
    let mut seen = BTreeSet::new();
    while let Some(path) = queue.pop() {
        let Some(prefab) = effects.get(path) else {
            continue;
        };
        if !seen.insert(prefab.path.as_str()) {
            continue;
        }
        match prefab.effect.as_ref().map(|effect| &effect.detail) {
            Some(EffectDetail::Apply(list)) if !list.to_owner => {
                queue.extend(list.effects.iter().map(String::as_str));
            }
            Some(EffectDetail::Random(random)) => {
                queue.extend(random.entries.iter().map(|(path, _)| path.as_str()));
            }
            _ => {}
        }
    }
    seen
}

/// Whether `finder` names the `Hostile`, `Hurtable` or `hostilevalidtarget` class.
fn finds_foes(finder: &Finder) -> bool {
    let foe = |class| matches!(class, Some("Hostile" | "Hurtable" | "hostilevalidtarget"));
    finder.filters().map(finder_class).any(foe)
}

/// Whether `prefab`'s `Throw` gate names no spawner whose `ThrowTarget` the engine runs, or, naming
/// none, holds no 0x72 of an arc rule it runs, which aims it then (FACT `FUN_140702450`).
fn throws_unrun(prefab: &Prefab, effects: &Prefabs) -> bool {
    prefab.throws.as_deref().is_some_and(|spawner| {
        if spawner.is_empty() {
            let own = prefab.thrower.as_deref();
            return !own.is_some_and(|own| (0..=2).contains(&own.arc));
        }
        let thrown = effects.get(spawner).and_then(Prefab::thrown);
        !thrown.is_some_and(super::ThrowTarget::runs)
    })
}

/// Whether `prefab` swings as a brain's ability ([`AREA_PHYSICS`]).
fn swings(prefab: &Prefab) -> bool {
    let class = prefab.brain_use.as_deref();
    class.is_some_and(|class| class.eq_ignore_ascii_case(AREA_PHYSICS))
}

/// Whether `used` swings whole as a brain's ability: an [`AREA_PHYSICS`] over a melee shape, its
/// 0x6C one a walker runs all of.
fn swings_whole(used: &Prefab) -> bool {
    swings(used) && used.melee.is_some() && used.swing.as_deref().is_some_and(|swing| !swing.unread)
}

/// Whether a walker casts `used` on itself when its [`AREA_PHYSICS`] shape meets a hostile, its
/// filter unread as every `AreaPhysics` on the install is hostile:
/// a self-cast with no finder behind a shape, run whole ([`casts_whole`]).
fn casts_on_touch(used: &Prefab, effects: &Prefabs) -> bool {
    let gated = swings(used) && used.brain_shape.is_some() && used.finder.is_none();
    gated && casts_whole(used, effects)
}

/// Whether a walker casts `used` on itself while its `finder` gate finds someone, as a mob's gate:
/// a self-cast with no finder of its own, run whole
/// ([`casts_whole`]).
fn casts_on_finding(used: &Prefab, effects: &Prefabs) -> bool {
    used.gate_finder.is_some() && used.finder.is_none() && casts_whole(used, effects)
}

/// Whether a walker's self-cast `used` runs whole: as a mob's but for its f11, which holds the use
/// to its end (FACT `FUN_1407426d0`) and so passes only where an effect of its f2 has its holder
/// removed, its end.
fn casts_whole(used: &Prefab, effects: &Prefabs) -> bool {
    let Some(cast) = used.self_cast.as_deref() else {
        return false;
    };
    let removes = |path: &String| effects.get(path).is_some_and(|e| e.sets_removal.is_some());
    let held = cast.field_11 && !cast.effects.iter().any(removes);
    let runs = SelfCast {
        field_11: false,
        ..cast.clone()
    }
    .runs_on_mob();
    runs && !held
}

/// The abilities a walker's brain uses, by their prefab keys (`walker`, libretrv-world); `None` for
/// another brain, a condition that may not hold, or an ability it cannot run whole.
fn walker_uses(prefab: &Prefab, effects: &Prefabs) -> Option<Vec<String>> {
    if !prefab.behaviour.as_ref()?.walks() || prefab.sequences.is_empty() {
        return None;
    }
    let mut uses = Vec::new();
    for Sequence {
        abilities,
        condition,
        ..
    } in &prefab.sequences
    {
        if !matches!(condition, None | Some(Condition::Always)) {
            return None;
        }
        for ability in abilities {
            let used = effects.get(ability)?;
            let whole = swings_whole(used);
            // Its f11 nothing or a slow alone, as a swing's f19 (a floating eye's ×0.6).
            let plain = |shooter: &Shooter| {
                let slows = shooter.cast_modifiers.is_empty() || shooter.slow().is_some();
                slows && shooter.cooldown == 0.0
            };
            let shoots = used.shooter.as_deref().is_some_and(plain)
                && used
                    .brain_use
                    .as_deref()
                    .is_some_and(|class| class.eq_ignore_ascii_case("Shoot"));
            let channels = used.channel.as_deref().is_some_and(ChannelUse::runs_whole);
            let casts = casts_on_touch(used, effects) || casts_on_finding(used, effects);
            if !(whole || shoots || channels || casts) {
                return None;
            }
            uses.push(prefab_key(ability));
        }
    }
    Some(uses)
}

/// Whether the engine runs the f14 of `spawn`: stat effects on the minions of a brain it runs
/// (`walker` and `minion`, libretrv-world; OBSERVED on walkers, INFERRED on a still one, the flask's
/// decoy) or on zone mobs ([`super::NPC_ZONE`]); a walker not of a zone spawn skips a bare 0x1D2.
fn runs_mods(spawn: &super::SpawnPrefabs, effects: &Prefabs) -> bool {
    let detail = |path: &String| Some(&effects.get(path)?.effect.as_ref()?.detail);
    let stats = |path: &String| matches!(detail(path), Some(EffectDetail::Stats(_)));
    let listed = |path: &String| match detail(path) {
        Some(EffectDetail::Apply(list)) => {
            let once = !list.held && !list.to_owner && list.delay <= 0.0;
            once && list.field_7.is_empty() && list.effects.iter().all(stats)
        }
        _ => false,
    };
    let walks = |path: &String| {
        let creature = effects.get(path);
        creature
            .and_then(|c| c.behaviour.as_ref())
            .is_some_and(Behaviour::walks)
    };
    let minion = |path: &String| {
        let creature = effects.get(path);
        let mob = creature.is_some_and(|c| c.kind == CREATURE && spawn.spawn_type == NPC_ZONE);
        let class = creature
            .and_then(|c| c.behaviour.as_ref())
            .map(|b| b.class.as_str());
        let runs =
            class.is_some_and(|class| BRAIN_CLASSES.iter().any(|c| c.eq_ignore_ascii_case(class)));
        mob || (runs && creature.is_some_and(|c| c.is_minion()))
    };
    let bare = |path: &String| {
        let bare = matches!(detail(path), Some(EffectDetail::Bare));
        bare && spawn.spawn_type != NPC_ZONE && spawn.prefabs.iter().all(walks)
    };
    let mods = |path: &String| stats(path) || listed(path) || bare(path);
    spawn.field_14.iter().all(mods) && spawn.prefabs.iter().all(minion)
}

/// The kinds of [`RUN`] the engine runs on a minion alone ([`Prefab::is_minion`]), and health on a
/// body ([`Prefab::is_body`]).
pub const MINION_KINDS: [u64; 7] = [
    HEALTH,
    BRAIN,
    BEHAVIOUR_HOST,
    super::TEXT_KEYS_COMPONENT,
    super::FUEL_POOLS_COMPONENT,
    super::FUEL_UPGRADES_COMPONENT,
    super::parts::PARTS_COMPONENT,
];

/// The class abilities' and use items' uses, by path ([`prefab_key`]), each class's abilities, and
/// whether the engine can run each ([`Readiness`], assessed once against the prefabs they reach).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AbilityUses {
    by_path: BTreeMap<String, AbilityUse>,
    /// Per class file stem: its bar's abilities in level order, then the role lists', then what
    /// swaps put on it.
    classes: BTreeMap<String, Vec<String>>,
    /// Per class file stem: the effects its prefab's f30 lists.
    class_worn: BTreeMap<String, Vec<String>>,
    /// The abilities the class prefabs name, without what swaps put on their bars.
    bar: BTreeSet<String>,
    /// Abilities a class or a swap names that the install does not hold.
    missing: BTreeSet<String>,
    /// Each ability's readiness ([`AbilityUses::with_readiness`]).
    ready: BTreeMap<String, Readiness>,
    /// The abilities that are pickers ([`AbilityUses::with_readiness`]).
    pickers: BTreeMap<String, Picker>,
    /// The items whose use alone runs ([`AbilityUses::drinkable`]).
    drinkable: BTreeSet<String>,
    /// Per class file stem: the passive it gives as another class's subclass
    /// ([`AbilityUses::subclass_passives`]).
    subclass_passives: BTreeMap<String, String>,
    /// Per ally ([`AbilityUses::ally`]): the effects of its list the engine runs, each judged as
    /// the list's one entry ([`AbilityUses::ally_runs`]).
    ally_runs: BTreeMap<String, BTreeSet<String>>,
    /// The equipment whose effect list (0x12A) its wearer wears ([`AbilityUses::gear`]).
    gear: BTreeSet<String>,
}

impl AbilityUses {
    /// A table of these uses, for tests and fixtures; the first of a path is kept. No ability is
    /// engine-ready until [`AbilityUses::with_readiness`].
    pub fn from_uses(uses: impl IntoIterator<Item = AbilityUse>) -> Self {
        let mut by_path = BTreeMap::new();
        for ability in uses {
            by_path.entry(ability.path.clone()).or_insert(ability);
        }
        Self {
            by_path,
            ..Self::default()
        }
    }

    /// The table with `abilities` as the class `stem`'s, for tests.
    #[must_use]
    pub fn with_class<'a>(
        mut self,
        stem: &str,
        abilities: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        self.classes.insert(
            stem.to_owned(),
            abilities.into_iter().map(prefab_key).collect(),
        );
        self
    }

    /// The table with the items `paths` as equipment whose effect list is worn
    /// ([`AbilityUses::gear`]), for tests.
    #[must_use]
    pub fn with_gear<'a>(mut self, paths: impl IntoIterator<Item = &'a str>) -> Self {
        self.gear.extend(paths.into_iter().map(prefab_key));
        self
    }

    /// The table with `effects` as the class `stem`'s f30, for tests.
    #[must_use]
    pub fn with_class_worn<'a>(
        mut self,
        stem: &str,
        effects: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let effects = effects.into_iter().map(prefab_key).collect();
        self.class_worn.insert(stem.to_owned(), effects);
        self
    }

    /// The table with each ability's readiness against `effects`, the prefabs they reach, and
    /// its pickers, as [`AbilityUses::load`] gives it (module docs).
    #[must_use]
    pub fn with_readiness(mut self, effects: &Prefabs) -> Self {
        self.ready = self
            .by_path
            .iter()
            .map(|(path, ability)| (path.clone(), Readiness::of(ability, effects)))
            .collect();
        self.pickers = self
            .by_path
            .iter()
            .filter_map(|(path, ability)| Some((path.clone(), Picker::of(ability, effects)?)))
            .collect();
        self.drinkable = (self.by_path.values())
            .filter(|ability| ability.consumes_charges())
            .filter(|ability| {
                let alone = AbilityUse {
                    worn_list: None,
                    ..(*ability).clone()
                };
                Readiness::of(&alone, effects).is_ready()
            })
            .map(|ability| ability.path.clone())
            .collect();
        self.ally_runs = (self.by_path.values())
            .filter(|ability| self.ally(&ability.path))
            .map(|ally| {
                let effects_of = ally
                    .worn_effects()
                    .map_or(&[][..], |list| &list.effects[..]);
                let runs = effects_of.iter().filter(|effect| {
                    let one = AbilityUse {
                        kind: UseKind::ItemEffects(ItemEffects {
                            effects: vec![(*effect).clone()],
                            ..ally.worn_effects().cloned().unwrap_or_default()
                        }),
                        worn_list: None,
                        ..ally.clone()
                    };
                    !effect.is_empty() && Readiness::of(&one, effects).chain_ready()
                });
                (ally.path.clone(), runs.cloned().collect())
            })
            .collect();
        self.check_fuel_picks();
        self.check_slot_swaps(effects);
        self
    }

    /// Changes the thrower at `path` by `change` into one its client predicts nothing of (f12
    /// false), for a data file's change at load (`libretrv_world::conveyance_forms`), and judges
    /// its readiness again against `effects` as a predicted one's: the engine runs it all the
    /// same, drawing nothing at its throw and telling its owner of its bullet as anyone's, as the
    /// client builds a spawn it did not predict (FACT `FUN_1407a9b70`, `FUN_1404ebb50`). Whether
    /// the table holds a thrower there.
    pub fn change_unpredicted_thrower(
        &mut self,
        path: &str,
        effects: &Prefabs,
        change: impl FnOnce(&mut Thrower),
    ) -> bool {
        let path = prefab_key(path);
        let Some(ability) = self.by_path.get_mut(&path) else {
            return false;
        };
        let UseKind::Thrower(throw) = &mut ability.kind else {
            return false;
        };
        change(throw);
        throw.predicted = true;
        let ready = Readiness::of(ability, effects);
        if let UseKind::Thrower(throw) = &mut ability.kind {
            throw.predicted = false;
        }
        self.ready.insert(path, ready);
        true
    }

    /// Whether the engine runs `effect` of the list of the ally at `path` ([`AbilityUses::ally`]):
    /// its chain judged as the list's one entry, so that what lands on the ally's player (a
    /// size while equipped) counts as landing.
    #[must_use]
    pub fn ally_runs(&self, path: &str, effect: &str) -> bool {
        let runs = self.ally_runs.get(&prefab_key(path));
        runs.is_some_and(|runs| runs.contains(effect))
    }

    /// A fuel picker plays its tiers, so it is ready only when each of them is (ours); one that is
    /// not goes into its [`Readiness::unread`].
    fn check_fuel_picks(&mut self) {
        let mut unready: Vec<(String, String)> = Vec::new();
        for ability in self.by_path.values() {
            let tiers = ability.fuel_pick().into_iter().flat_map(|pick| &pick.tiers);
            let unready_tiers = tiers.filter(|(_, item)| !self.engine_ready(item));
            unready.extend(unready_tiers.map(|(_, item)| (ability.path.clone(), item.clone())));
        }
        for (path, tier) in unready {
            if let Some(ready) = self.ready.get_mut(&path) {
                ready.unread.push(tier);
            }
        }
    }

    /// A slot swap names a slot type, not an item, so an ability's chain cannot see what its swap
    /// plays: the ability is ready only when a class list names it and, on each list naming it, an
    /// item of that slot type is (the neon ninja's D21; FACT `FUN_1407a1300` needs that item), else
    /// the swap goes into its [`Readiness::unread`], one at a time, since that may make another's
    /// item unready.
    fn check_slot_swaps(&mut self, effects: &Prefabs) {
        let mut swaps: Vec<(String, String, i64)> = Vec::new();
        for (path, ability) in &self.by_path {
            let ready = self.ready.get(path);
            if ready.is_some_and(|ready| ready.kinds.contains_key(&super::SLOT_SWAP_COMPONENT)) {
                for prefab in effects.reach(ability.reaches()).prefabs {
                    if let Some(swap) = prefab.slot_swap() {
                        swaps.push((path.clone(), prefab.path.clone(), swap.plays));
                    }
                }
            }
        }
        let unready = |table: &Self, (path, _, plays): &(String, String, i64)| {
            let slot = |item: &String| table.by_path.get(item).and_then(|held| held.slot_type);
            let ready = |list: &Vec<String>| {
                list.iter()
                    .any(|item| slot(item) == Some(*plays) && table.engine_ready(item))
            };
            let lists: Vec<&Vec<String>> = table
                .classes
                .values()
                .filter(|list| list.contains(path))
                .collect();
            lists.is_empty() || lists.iter().any(|list| !ready(list))
        };
        while let Some(at) = swaps.iter().position(|swap| unready(self, swap)) {
            let (path, swap, _) = swaps.swap_remove(at);
            if let Some(ready) = self.ready.get_mut(&path) {
                ready.unread.push(swap);
            }
        }
    }

    /// Reads the abilities of the class prefabs, the swaps and `catalog`'s use items, gems and
    /// foods with item effects (worn while equipped, as a gem's), whether the engine can run each ([`AbilityUses::with_readiness`]), and the one table of
    /// prefabs ([`Prefabs`]): every prefab under [`super::ABILITY_PREFABS`], the prefabs of `more`
    /// (the world's mobs and props), and what any of them reaches, each parsed once. An ability
    /// item that does not parse is kept with no use; the prefabs missing ([`AbilityUses::missing`],
    /// [`Prefabs::missing`]) and unreadable ([`Prefabs::unreadable`]) are noted.
    ///
    /// # Errors
    ///
    /// [`Error`] when an archive entry cannot be read.
    pub fn load(
        install: &Install,
        catalog: &ItemCatalog,
        more: impl IntoIterator<Item = String>,
    ) -> Result<(Self, Prefabs), Error> {
        let (mut classes, mut class_worn) = (BTreeMap::new(), BTreeMap::new());
        let mut subclass_passives = BTreeMap::new();
        let selected = install
            .entries_in_dir(CLASS_DIR)
            .filter(|entry| entry.extension() == Some("binfab"));
        for (entry, data) in install.scan(selected) {
            let stem = entry.name().strip_suffix(".binfab").unwrap_or(entry.name());
            let data = data?;
            classes.insert(stem.to_owned(), class_abilities(&data));
            class_worn.insert(stem.to_owned(), class_effects_worn(&data));
            let passive = super::class_gear(&data).and_then(|gear| gear.subclass_item);
            if let Some(passive) = passive {
                subclass_passives.insert(stem.to_owned(), prefab_key(&passive));
            }
        }
        // Every ability prefab, parsed once: the swaps are found among them and the table takes
        // them, and the bytes are kept for the ability items (copied, so that the archive
        // buffers the scan shares can go).
        let mut parsed: BTreeMap<String, Option<Prefab>> = BTreeMap::new();
        let mut files: BTreeMap<String, bytes::Bytes> = BTreeMap::new();
        for (entry, data) in install.scan(install.entries(&format!("{ABILITY_PREFABS}**.binfab"))?)
        {
            let path = prefab_key(entry.path());
            let data = bytes::Bytes::copy_from_slice(&data?);
            parsed.insert(path.clone(), Prefab::read(&path, &data));
            files.insert(path, data);
        }
        let swaps: Vec<super::Swap> = parsed
            .values()
            .filter_map(|prefab| match &prefab.as_ref()?.effect.as_ref()?.detail {
                EffectDetail::Swap(pairs) => Some(pairs),
                _ => None,
            })
            .flatten()
            .cloned()
            .collect();
        // A prefab's file from the scan, else from the install; `None` for one the install lacks.
        let file = |path: &str| -> Result<Option<bytes::Bytes>, Error> {
            if let Some(data) = files.get(path) {
                return Ok(Some(data.clone()));
            }
            match install.entry(&format!("prefabs/{path}.binfab")) {
                Some(entry) => install.read_entry(entry).map(Some),
                None => Ok(None),
            }
        };
        // Reads the ability at `path` into the table, or notes it missing.
        let read_ability = |table: &mut Self, path: &String| -> Result<(), Error> {
            match file(path)? {
                Some(data) => {
                    let ability = AbilityUse::read(path, &data).unwrap_or_else(|| AbilityUse {
                        path: path.clone(),
                        ..AbilityUse::default()
                    });
                    table.by_path.insert(path.clone(), ability);
                }
                None => {
                    table.missing.insert(path.clone());
                }
            }
            Ok(())
        };
        let mut table = Self {
            class_worn,
            ..Self::default()
        };
        for path in subclass_passives.values() {
            read_ability(&mut table, path)?;
        }
        table.subclass_passives = subclass_passives;
        for (stem, mut abilities) in classes {
            table.bar.extend(abilities.iter().cloned());
            // What a swap puts on the bar and a fuel picker's tiers, until nothing more comes (a
            // swap of a swap).
            let mut at = 0;
            while at < abilities.len() {
                let from = abilities[at].clone();
                let fuel = parsed.get(&from).and_then(Option::as_ref);
                let fuel = fuel.filter(|prefab| prefab.has(FUEL_PICK_USE));
                let fuel = fuel.and_then(|_| AbilityUse::read(&from, files.get(&from)?));
                let tiers = fuel
                    .iter()
                    .flat_map(|fuel| fuel.fuel_pick())
                    .flat_map(|p| &p.tiers);
                let tiers = tiers.map(|(_, tier)| tier.clone());
                let swapped = swaps.iter().filter(|swap| swap.from == from);
                for to in swapped.map(|swap| swap.to.clone()).chain(tiers) {
                    if !to.is_empty() && !abilities.contains(&to) {
                        abilities.push(to);
                    }
                }
                at += 1;
            }
            for path in &abilities {
                if table.by_path.contains_key(path) || table.missing.contains(path) {
                    continue;
                }
                read_ability(&mut table, path)?;
            }
            table.classes.insert(stem, abilities);
        }
        // An equipped food's 0x12A (FACT, every `item/food` prefab equips as Edible), worn while it
        // sits in the class inventory: Alchemystic's Insight's reveal tag among them.
        let food = |item: &super::ItemDef| {
            item.equip
                .as_ref()
                .is_some_and(|e| e.slot_type == super::slot_type::EDIBLE)
        };
        // A Geode suit's module tool, a self-cast or a grapple, which a cave's engine runs (its
        // world's `geode::tools`); trvd runs it nowhere else.
        let module = |item: &super::ItemDef| {
            let discovery = prefab_key(&item.path).starts_with(DISCOVERY_PREFABS);
            discovery && (item.has(SELF_CAST_USE) || item.has(GRAPPLE_USE))
        };
        let used = catalog.items.iter().filter(|item| {
            item.has(THROWER_USE)
                || item.has(NET_USE)
                || item.has(LAUNCHER_USE)
                || ((item.gem.is_some() || food(item)) && item.has(ITEM_EFFECTS_USE))
                || module(item)
        });
        for item in used {
            let path = prefab_key(&item.path);
            if !table.by_path.contains_key(&path)
                && let Some(ability) = file(&path)?.and_then(|data| AbilityUse::read(&path, &data))
            {
                table.by_path.insert(path, ability);
            }
        }
        // The equipment with an effect list, worn while equipped (FACT `FUN_1406cf620`: the
        // Catastrophe banner's `catastrophe_vision_banner`, a delve banner's
        // `banner_show_nonpvp`).
        let gear = catalog.items.iter().filter(|item| {
            let gear = prefab_key(&item.path).starts_with(GEAR_PREFABS);
            gear && item.gem.is_none() && item.has(ITEM_EFFECTS_USE)
        });
        for item in gear {
            let path = prefab_key(&item.path);
            let read = |data: &[u8]| AbilityUse::read(&path, data);
            let worn = (table.by_path.get(&path).cloned()).or(file(&path)?.and_then(|d| read(&d)));
            if let Some(ability) = worn.filter(|ability| ability.worn_effects().is_some()) {
                table.gear.insert(path.clone());
                table.by_path.entry(path).or_insert(ability);
            }
        }
        // The flasks and their emblems, each with its use or its worn list.
        let flasks = format!("{FLASK_PREFABS}*.binfab");
        for (entry, data) in install.scan(install.entries(&flasks)?) {
            let path = prefab_key(entry.path());
            let ability = AbilityUse::read(&path, &data?);
            let used = |kind| {
                ability
                    .as_ref()
                    .is_some_and(|a| a.components.contains(&kind))
            };
            if (used(SELF_CAST_USE) || used(ITEM_EFFECTS_USE))
                && !table.by_path.contains_key(&path)
                && let Some(ability) = ability
            {
                table.by_path.insert(path, ability);
            }
        }
        // The allies with an effect list ([`ALLY_PREFABS`]), worn while chosen. Their 0x9A is the
        // ally the host stands beside its player, not a familiar of the bar.
        let allies = format!("{ALLY_PREFABS}*.binfab");
        for (entry, data) in install.scan(install.entries(&allies)?) {
            let (path, data) = (prefab_key(entry.path()), data?);
            let ally = AbilityUse::read(&path, &data).filter(|ally| {
                ally.slot_type == Some(ALLY_SLOT_TYPE)
                    && ally.components.contains(&ITEM_EFFECTS_USE)
            });
            if let Some(ally) = ally
                && !table.by_path.contains_key(&path)
            {
                // Its list is its use, wherever its 0x9A stands in the file (19 of the 475
                // install's put it first).
                let list = binfab::parse_entity(&data).ok().and_then(|entity| {
                    let doc = binfab::parse_sections(entity.component(ITEM_EFFECTS_USE)?);
                    Some(ItemEffects::read(doc.sections.first()?))
                });
                let ally = AbilityUse {
                    kind: list.map_or(ally.kind, UseKind::ItemEffects),
                    familiar: None,
                    ..ally
                };
                table.by_path.insert(path, ally);
            }
        }
        let start: Vec<String> = parsed
            .keys()
            .cloned()
            .chain(more)
            .chain(table.class_worn.values().flatten().cloned())
            .chain(
                table
                    .by_path
                    .values()
                    .flat_map(|ability| ability.reaches().into_iter().map(str::to_owned)),
            )
            .collect();
        let prefabs = Prefabs::load(start, |path| {
            if let Some(prefab) = parsed.remove(path) {
                return Ok(prefab.map_or(Fetched::Unreadable, |prefab| {
                    Fetched::Prefab(Box::new(prefab))
                }));
            }
            Ok(Fetched::of(path, file(path)?.as_deref()))
        })?;
        Ok((table.with_readiness(&prefabs), prefabs))
    }

    /// The use of the ability at `path` ([`prefab_key`] is applied).
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&AbilityUse> {
        self.by_path.get(&prefab_key(path))
    }

    /// Every ability, in path order.
    pub fn iter(&self) -> impl Iterator<Item = &AbilityUse> {
        self.by_path.values()
    }

    /// The class file stems, in order.
    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.classes.keys().map(String::as_str)
    }

    /// The abilities of the class `stem` (module docs), in order; none for a class it does not
    /// know.
    pub fn class_abilities(&self, stem: &str) -> impl Iterator<Item = &str> {
        self.classes
            .get(stem)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    /// The effects the class `stem`'s prefab puts on its player, its f30 in order (INFERRED
    /// `FUN_1406449d0`; OBSERVED the Fae Trickster's switch frames), each worn when its chain is
    /// ready ([`Readiness::of_chain`]); none for a class it does not know.
    pub fn class_worn(&self, stem: &str) -> impl Iterator<Item = &str> {
        self.class_worn
            .get(stem)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    /// The passive the class `stem` gives as another class's subclass, its prefab path (module
    /// docs); none for a class it does not know.
    #[must_use]
    pub fn subclass_passive(&self, stem: &str) -> Option<&str> {
        self.subclass_passives.get(stem).map(String::as_str)
    }

    /// Every class's subclass passive, by class file stem (module docs).
    pub fn subclass_passives(&self) -> impl Iterator<Item = (&str, &str)> {
        let passives = self.subclass_passives.iter();
        passives.map(|(stem, path)| (stem.as_str(), path.as_str()))
    }

    /// The table with `path` as the class `stem`'s subclass passive, for tests.
    #[must_use]
    pub fn with_subclass_passive(mut self, stem: &str, path: &str) -> Self {
        let path = prefab_key(path);
        self.subclass_passives.insert(stem.to_owned(), path);
        self
    }

    /// The abilities the class prefabs name, without what swaps put on their bars, in path
    /// order.
    pub fn bar(&self) -> impl Iterator<Item = &str> {
        self.bar.iter().map(String::as_str)
    }

    /// The abilities a class or a swap names that the install does not hold, in path order.
    pub fn missing(&self) -> impl Iterator<Item = &str> {
        self.missing.iter().map(String::as_str)
    }

    /// How many abilities it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_path.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
    }

    /// What the engine would need to run the ability at `path` (module docs; [`prefab_key`] is
    /// applied); `None` for an ability it does not hold or whose readiness was not assessed
    /// ([`AbilityUses::with_readiness`]).
    #[must_use]
    pub fn readiness(&self, path: &str) -> Option<&Readiness> {
        self.ready.get(&prefab_key(path))
    }

    /// Whether the engine can run all of the ability at `path` ([`AbilityUses::readiness`]);
    /// false for an ability it does not hold or has not assessed.
    #[must_use]
    pub fn engine_ready(&self, path: &str) -> bool {
        self.readiness(path).is_some_and(Readiness::is_ready)
    }

    /// How many of its abilities are engine-ready.
    #[must_use]
    pub fn engine_ready_count(&self) -> usize {
        self.ready.values().filter(|ready| ready.is_ready()).count()
    }

    /// Whether the engine runs the use of the item at `path` that consumes its charges
    /// ([`AbilityUse::consumes_charges`]): its 0x10E, its f2 chain and its 0x174, not its worn
    /// list, whose effects go on each as its own chain allows. A flask whose emblem listener does
    /// not run yet is drinkable all the same.
    #[must_use]
    pub fn drinkable(&self, path: &str) -> bool {
        self.drinkable.contains(&prefab_key(path))
    }

    /// Whether the item at `path` is equipment whose effect list (0x12A) its wearer wears while it
    /// is equipped, effect by effect where the whole does not run yet, as an emblem's does.
    #[must_use]
    pub fn gear(&self, path: &str) -> bool {
        self.gear.contains(&prefab_key(path))
    }

    /// Whether the item at `path` is an ally with an effect list ([`ALLY_PREFABS`]), whose list
    /// goes on effect by effect where the whole does not run yet, as an emblem's does.
    #[must_use]
    pub fn ally(&self, path: &str) -> bool {
        let path = prefab_key(path);
        let held = self.by_path.get(&path);
        let prefabs = ALLY_PREFABS
            .strip_prefix("prefabs/")
            .unwrap_or(ALLY_PREFABS);
        path.starts_with(prefabs) && held.is_some_and(|ally| ally.slot_type == Some(ALLY_SLOT_TYPE))
    }

    /// Sets the cooldown f3 of the self-cast at `path` to `seconds`, a data row's trial value
    /// (`libretrv_world::flask`): its file value before, `None` when it holds no self-cast.
    pub fn set_cooldown(&mut self, path: &str, seconds: f64) -> Option<f64> {
        match &mut self.by_path.get_mut(&prefab_key(path))?.kind {
            UseKind::SelfCast(cast) => Some(std::mem::replace(&mut cast.cooldown, seconds)),
            _ => None,
        }
    }

    /// The picker at `path`, as a begin names it.
    #[must_use]
    pub fn picker(&self, path: &str) -> Option<&Picker> {
        self.pickers.get(&prefab_key(path))
    }

    /// Its pickers, by path, in path order.
    pub fn pickers(&self) -> impl Iterator<Item = (&str, &Picker)> {
        self.pickers
            .iter()
            .map(|(path, picker)| (path.as_str(), picker))
    }
}

/// A bar item that plays another: a 0x144 whose use is itself or a 0x12A (FACT `FUN_1406cc050`,
/// `FUN_1406e57e0`). A 0x224 that 0x12A wears for its own slot type is its rule, by which the
/// weapon sets what it plays. A bare picker, with no 0x224 (nor a worn prefab not read, which
/// may be one), plays its prefab's; its class is the one whose list names it, and the weapon its
/// shooters want is 0x84 slot 0 (FACT `FUN_14078d4f0`; 15 of the
/// install's 19 0x144 prefabs are bare, 11 of them on class bars).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    /// 0x144 s1.f0: the slot type it plays until a weapon says otherwise.
    pub default: i64,
    /// The 0x224, `None` for a bare picker.
    pub rule: Option<EquipmentAbility>,
}

impl Picker {
    /// The weapon slot a bare picker's shooters want bound (FACT `FUN_14078d4f0`).
    pub const BARE_WEAPON_SLOT: i64 = 0;

    fn of(ability: &AbilityUse, effects: &Prefabs) -> Option<Self> {
        let own_rule = |path: &String| match &effects.get(path)?.effect.as_ref()?.detail {
            EffectDetail::EquipmentAbility(rule) if Some(rule.picker_slot) == ability.slot_type => {
                Some(rule.clone())
            }
            _ => None,
        };
        // A worn 0x224 for another slot type, or a worn prefab not read, may be a rule.
        let any_rule = |path: &String| {
            effects
                .get(path)
                .is_none_or(|worn| worn.has(super::EQUIPMENT_ABILITY_COMPONENT))
        };
        let rule = match &ability.kind {
            UseKind::ItemEffects(worn) => match worn.effects.iter().find_map(own_rule) {
                None if worn.effects.iter().any(any_rule) => return None,
                rule => rule,
            },
            UseKind::Other(super::VARIANT_COMPONENT) => None,
            _ => return None,
        };
        Some(Self {
            default: ability.plays?,
            rule,
        })
    }

    /// The slot type of the weapon its shooters want bound: its rule's, else
    /// [`Picker::BARE_WEAPON_SLOT`].
    #[must_use]
    pub fn weapon_slot(&self) -> i64 {
        self.rule
            .as_ref()
            .map_or(Self::BARE_WEAPON_SLOT, |rule| rule.weapon_slot)
    }

    /// The slot types it may play: its prefab's, then its rule's variants'.
    pub fn slots(&self) -> impl Iterator<Item = i64> + '_ {
        let variants = self.rule.iter().flat_map(|rule| &rule.variants);
        std::iter::once(self.default).chain(variants.map(|(_, slot)| *slot))
    }
}

/// Which of the readiness lists a component kind is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum KindList {
    /// [`RUN`].
    Run,
    /// [`IGNORED`].
    Ignored,
    /// [`PASSIVE`].
    Passive,
    /// None of them: the engine cannot run it.
    Unknown,
}

impl KindList {
    /// The list `kind` is in.
    #[must_use]
    pub fn of(kind: u64) -> Self {
        if RUN.contains(&kind) {
            Self::Run
        } else if IGNORED.iter().any(|(ignored, _)| *ignored == kind) {
            Self::Ignored
        } else if PASSIVE.iter().any(|(passive, _)| *passive == kind) {
            Self::Passive
        } else {
            Self::Unknown
        }
    }
}

/// Whether the prefabs `reach` reached name the path `absent`, or it is `worn`, and only in 0x5C
/// lists.
fn listed_only(reach: &super::Reach<'_>, absent: &str, worn: bool) -> bool {
    let mut naming = (reach.prefabs.iter())
        .filter(|prefab| (prefab.reaches().into_iter()).any(|path| prefab_key(path) == absent))
        .peekable();
    (worn || naming.peek().is_some())
        && naming.all(|prefab| {
            matches!(prefab.effect.as_ref().map(|effect| &effect.detail),
                Some(EffectDetail::Apply(list)) if list.effects.iter().any(|path| path == absent))
        })
}

/// What the engine would need to run one ability ([`AbilityUses::readiness`], module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Readiness {
    /// Its use component, `None` when it has none.
    pub use_kind: Option<u64>,
    /// Every component kind of the item and of its chain, with its list.
    pub kinds: BTreeMap<u64, KindList>,
    /// Prefabs the chain names that are missing.
    pub missing: Vec<String>,
    /// Those of them that only 0x5C lists, or the item's own 0x12A, name, which the engine skips,
    /// applying the rest of each list, and a 0x2A6's missing entries,
    /// whose draw gives nothing (FACT `FUN_140797620`): not missing.
    pub skipped: Vec<String>,
    /// Prefabs the chain names whose files do not parse ([`Prefabs::unreadable`]).
    pub unreadable: Vec<String>,
    /// The item or the prefabs of the chain with a finder, an explosion, a 0x244 or a 0x158 of no
    /// shape (none, kind 0 or a kind [`super::MeleeShape`] does not know). A projectile's may be
    /// none: the ice mage's icicle hits nothing itself.
    pub shapeless: Vec<String>,
    /// Finder, inline effect, 0x11A place, brain, 0x11E and condition classes the engine does not
    /// run.
    pub unknown_classes: Vec<String>,
    /// The prefabs of the chain with a field the engine does not run, as each kind's `unread`,
    /// `runs_all` or `runs_whole` answers, and the item's own (`walker_uses`,
    /// [`Thrower::runs_all`]), and the cases [`Readiness::of`] tests inline: a 0x2BA of a mode but
    /// [`GRAPH_MODE`] and [`NAMED_MODE`], a 0x298 that shows, a 0x216 but on a 0x5C not held or one
    /// that hides on an ability entity, a jump trigger with f1, an energy set with f4, an energy
    /// VFX with an s1.f0, a zone or ranked impact's creature, one of [`MINION_KINDS`] on a prefab
    /// that is no minion, and the item's charges that remove it at none
    /// ([`ItemCharges::removed_at_empty`]).
    pub unread: Vec<String>,
}

impl Readiness {
    /// What `ability` needs, with `effects` the prefabs it reaches (module docs).
    #[must_use]
    pub fn of(ability: &AbilityUse, effects: &Prefabs) -> Self {
        let mut ready = Self::reaching(ability, ability.reaches(), effects, None, false);
        // A player's chain puts its pulls on mobs, which the authority moves toward their caster
        // alone, and its zone impacts bear mobs a player would own,
        // which trvd does not model.
        // Its damage modifiers run wherever they land, one with a capacity too.
        // Its pulses at a bone stand where trvd poses no player, and its targets are each
        // their own check. Its tag finders run, its
        // scatters on the server's dice, its arcs fanned from
        // its facing (FACT `FUN_14086bbc0`).
        let reach = effects.reach_by(ability.reaches(), false, true);
        let creature = |path: &str| effects.get(path).is_some_and(|own| own.kind == CREATURE);
        let mut impacts = reach.prefabs.iter().filter_map(|p| p.spawner.as_deref());
        let bears = impacts.any(|impact| impact.spawn_type == NPC_ZONE && creature(&impact.prefab));
        let mob_only = reach
            .prefabs
            .iter()
            .any(|p| match p.effect.as_ref().map(|e| &e.detail) {
                Some(EffectDetail::Pulse(pulse)) => p.finder.is_none() && pulse.sits_aside(),
                Some(EffectDetail::Spawn(spawn)) => spawn.target.is_some(),
                _ => false,
            });
        // A familiar's NPC is not among what it reaches; its form is judged where the install
        // holds it.
        let npc = ability.familiar.as_deref().and_then(|npc| effects.get(npc));
        let formless = npc.is_some_and(|npc| npc.familiar_form().is_none());
        // A pull behind another effect kind is not run either.
        let unrun_pull = |p: &&Prefab| {
            let detail = p.effect.as_ref().map(|e| &e.detail);
            let runs = matches!(detail, Some(EffectDetail::Pull(pull)) if !pull.unread());
            p.components.contains(&super::PULL_COMPONENT) && !runs
        };
        let pulls = reach.prefabs.iter().any(unrun_pull);
        if pulls || bears || mob_only || formless {
            ready.unread.push(ability.path.clone());
        }
        ready
    }

    /// What the brain ability at `path` needs as a mob's use (ours): a swing whole as a walker's (`walker_uses`), its slow on the mob's sheet, a timed state read whole ([`TimedUse::unread`]) or a self-cast with no finder
    /// that runs whole ([`SelfCast::runs_on_mob`]) or a `Shoot` shooter, one pass a use (FACT
    /// `FUN_14078ecd0`), or a channel run whole
    /// ([`ChannelUse::runs_whole`]), or a leap read whole ([`LeapUse::unread`]), or a throw a mob runs whole ([`BrainThrow::runs_on_mob`]), and the chain
    /// from it, its use run; [`Readiness::chain_ready`] answers.
    #[must_use]
    pub fn of_brain_use(path: &str, effects: &Prefabs) -> Self {
        let item = AbilityUse {
            path: prefab_key(path),
            ..AbilityUse::default()
        };
        let timed = |used: &Prefab| used.timed.as_deref().is_some_and(|timed| !timed.unread);
        let cast = |used: &Prefab| {
            let runs = used.self_cast.as_deref().is_some_and(SelfCast::runs_on_mob);
            runs && used.finder.is_none()
        };
        let shoots = |used: &Prefab| {
            let class = used.brain_use.as_deref();
            used.shooter.is_some() && class.is_some_and(|class| class.eq_ignore_ascii_case("Shoot"))
        };
        let channels = |used: &Prefab| used.channel.as_deref().is_some_and(ChannelUse::runs_whole);
        let leaps = |used: &Prefab| used.leap.as_deref().is_some_and(|leap| !leap.unread);
        let throws = |used: &Prefab| used.thrower.as_deref().is_some_and(BrainThrow::runs_on_mob);
        let patterns = |used: &Prefab| {
            used.pattern
                .as_deref()
                .is_some_and(SpawnPattern::runs_on_mob)
        };
        let whole = effects.get(path).is_some_and(|used| {
            let runs = timed(used) || cast(used) || shoots(used) || channels(used) || leaps(used);
            let runs = runs || throws(used) || patterns(used);
            swings_whole(used) || runs
        });
        let own = whole.then(|| prefab_key(path));
        let mut ready = Self::reaching(&item, vec![path], effects, own, true);
        if !whole {
            ready.unread.push(prefab_key(path));
        }
        ready
    }

    /// What the chain from the prefab at `path` needs with no item, as a trap cell spawns it
    /// (ours): [`Readiness::of`] an item that names it alone, with no use, so that
    /// [`Readiness::chain_ready`] answers.
    #[must_use]
    pub fn of_chain(path: &str, effects: &Prefabs) -> Self {
        let item = AbilityUse {
            path: prefab_key(path),
            ..AbilityUse::default()
        };
        Self::reaching(&item, vec![path], effects, None, false)
    }

    /// What `ability` needs, the chain the prefabs from `start` reach, `own` a mob's use run beside
    /// a walker's swings, a `mob`'s chain stopping at an [`super::NPC_RANKED`] impact's creature.
    fn reaching<'a>(
        ability: &'a AbilityUse,
        start: Vec<&'a str>,
        effects: &'a Prefabs,
        own: Option<String>,
        mob: bool,
    ) -> Self {
        let started: BTreeSet<String> = start.iter().map(|path| prefab_key(path)).collect();
        let reach = effects.reach_by(start, mob, true);
        let mut kinds: BTreeSet<u64> = ability
            .components
            .iter()
            .copied()
            .filter(|kind| *kind != REQUIREMENTS_COMPONENT)
            // A melee's, a teleport's, a charge's, a leap's, a charged shooter's, a blast leap's, a
            // channel's, a breath's, a multishot's, a blink's or a charged throw's own use is no
            // kind of its chain.
            .filter(|kind| match ability.kind {
                UseKind::Melee(_) => *kind != super::MELEE_COMPONENT,
                UseKind::Dash(_) | UseKind::Rush(_) | UseKind::Leap(_) => *kind != DASH_COMPONENT,
                UseKind::Charged(_) => *kind != CHARGED_USE,
                UseKind::BlastLeap(_) => *kind != BLAST_LEAP_USE,
                UseKind::Channel(_) => *kind != CHANNEL_USE,
                UseKind::Breath(_) => *kind != BREATH_USE,
                UseKind::Multishot(_) => *kind != MULTISHOT_USE,
                UseKind::Blink(_) => *kind != BLINK_USE,
                UseKind::Grapple(_) => *kind != GRAPPLE_USE,
                UseKind::Animated(_) => *kind != ANIMATED_USE,
                UseKind::Thrower(Thrower {
                    charge: Some(_), ..
                }) => *kind != CHARGED_THROW_USE,
                _ => true,
            })
            .collect();
        let mut classes: BTreeSet<&str> = BTreeSet::new();
        let mut finders: Vec<&Finder> = ability.finder.iter().collect();
        let mut shapeless = Vec::new();
        let mut unread = Vec::new();
        // Classes of places, brains, brain uses and conditions, each with the classes the engine
        // runs.
        let mut named: Vec<(&str, &[&str])> = Vec::new();
        if matches!(&ability.kind, UseKind::Thrower(throw) if !throw.runs_all())
            || matches!(&ability.kind, UseKind::Launcher(launcher) if !launcher.runs_all())
            || (matches!(ability.kind, UseKind::Melee(_)) && !ability.melee_reaches_own())
            || matches!(&ability.kind, UseKind::Fan(fan) if fan.unread)
            || matches!(&ability.kind, UseKind::Multishot(shot) if shot.unread)
            || matches!(&ability.kind, UseKind::Charged(charged) if !charged.tiers.contains_key(&0))
            || matches!(&ability.kind, UseKind::BlastLeap(leap) if leap.unknown())
            || matches!(&ability.kind, UseKind::Channel(channel) if !channel.runs_whole())
            || matches!(&ability.kind, UseKind::Breath(breath) if breath.unread())
            || matches!(&ability.kind, UseKind::Blink(blink) if blink.unread)
            || matches!(&ability.kind, UseKind::Grapple(grapple) if grapple.unread)
            || matches!(&ability.kind, UseKind::Animated(animated) if animated.unread)
            || (ability.charges.as_ref()).is_some_and(|charges| charges.removed_at_empty)
        {
            unread.push(ability.path.clone());
        }
        if ability.finder.as_ref().is_some_and(Finder::shapeless) {
            shapeless.push(ability.path.clone());
        }
        // An item's own 0x11E too (an NPC's, the install's throws), by its prefab's class.
        if ability.components.contains(&super::BRAIN_USE_COMPONENT) {
            let own = effects.get(&ability.path);
            let unrun_gate = own.is_some_and(|own| throws_unrun(own, effects));
            match own.and_then(|own| own.brain_use.as_deref()) {
                Some(class) if !class.eq_ignore_ascii_case(AREA_PHYSICS) && !unrun_gate => {
                    named.push((class, &BRAIN_USES[..]));
                }
                _ => unread.push(ability.path.clone()),
            }
        }
        // What a pickup puts on its taker, a minion's upgrade on the minion, or the item on its own
        // player.
        let landing = on_holder(own_effects(ability), effects);
        let taken: BTreeSet<&str> = (reach.prefabs.iter())
            .flat_map(|prefab| {
                let minion = prefab.upgrades.as_ref().filter(|_| prefab.is_minion());
                let upgraded = minion.into_iter().flat_map(super::FuelUpgrades::effects);
                prefab
                    .pickup_effects
                    .iter()
                    .map(String::as_str)
                    .chain(upgraded)
            })
            .chain(landing)
            .chain(on_allies(&reach.prefabs, effects))
            .collect();
        let swung: BTreeSet<String> = reach
            .prefabs
            .iter()
            .filter_map(|prefab| walker_uses(prefab, effects))
            .flatten()
            .chain(own)
            .collect();
        // A turret's own throw, run whole on it.
        let turret_thrown: BTreeSet<&str> = (reach.prefabs.iter())
            .filter_map(|prefab| effects.turret_throw(prefab))
            .filter(|used| {
                used.thrower
                    .as_deref()
                    .is_some_and(BrainThrow::runs_on_turret)
            })
            .map(|used| used.path.as_str())
            .collect();
        // A drain takes health of a minion alone: one its 0x140 puts on, or what a 0x108 finding minions puts on.
        let found_by_owner = (reach.prefabs.iter()).filter_map(|prefab| {
            let finds = prefab.finder.as_deref().is_some_and(Finder::owned);
            match &prefab.effect.as_ref()?.detail {
                EffectDetail::Pulse(pulse) if finds => Some(pulse.applies.effect.as_str()),
                _ => None,
            }
        });
        let on_found = effects
            .reach_by(found_by_owner.collect::<Vec<_>>(), mob, true)
            .prefabs;
        let drained: BTreeSet<&str> = (reach.prefabs.iter())
            .filter(|prefab| prefab.is_minion())
            .flat_map(|prefab| {
                prefab
                    .at_spawn
                    .iter()
                    .flat_map(|at_spawn| &at_spawn.effects)
            })
            .map(String::as_str)
            .chain(on_found.iter().map(|prefab| prefab.path.as_str()))
            .collect();
        // What a player's 0x11A spawns with f9 false alone drops nothing.
        let spawned = |drops: bool| {
            (reach.prefabs.iter())
                .filter_map(move |prefab| match &prefab.effect.as_ref()?.detail {
                    EffectDetail::Spawn(spawn) if spawn.flags[1] == drops => Some(&spawn.prefabs),
                    _ => None,
                })
                .flatten()
                .map(String::as_str)
        };
        let dropping: BTreeSet<&str> = spawned(true).collect();
        let lootless: BTreeSet<&str> = (spawned(false).filter(|_| !mob))
            .filter(|path| !dropping.contains(path))
            .collect();
        // An aura ends with the 0x108 that applied it alone: one named otherwise never ends.
        let unpulsed: BTreeSet<String> = (reach.prefabs.iter())
            .flat_map(|prefab| {
                let pulsed = match prefab.effect.as_ref().map(|effect| &effect.detail) {
                    Some(EffectDetail::Pulse(pulse)) => Some(prefab_key(&pulse.applies.effect)),
                    _ => None,
                };
                let named = prefab.reaches().into_iter().map(prefab_key);
                named.filter(move |path| pulsed.as_ref() != Some(path))
            })
            .chain(started.iter().cloned())
            .collect();
        for prefab in &reach.prefabs {
            let runs_swing = swung.contains(&prefab.path);
            let used = [
                super::MELEE_COMPONENT,
                TIMED_USE,
                CHANNEL_USE,
                DASH_COMPONENT,
            ];
            kinds.extend(
                prefab
                    .components
                    .iter()
                    .copied()
                    .filter(|kind| !(runs_swing && used.contains(kind))),
            );
            let shaped = match prefab.effect.as_ref().map(|effect| &effect.detail) {
                Some(EffectDetail::ShapedHit(hit)) => Some(&hit.finder),
                _ => None,
            };
            let targeted = match prefab.effect.as_ref().map(|effect| &effect.detail) {
                Some(EffectDetail::Spawn(spawn)) => spawn.target.as_ref().map(|t| &t.finder),
                _ => None,
            };
            let own = prefab
                .finder
                .as_deref()
                .into_iter()
                .chain(prefab.gate_finder.as_deref());
            finders.extend(own.chain(shaped).chain(targeted));
            if let Some(at_spawn) = &prefab.at_spawn {
                classes.extend(at_spawn.inline.iter().map(|inline| inline.class.as_str()));
            }
            let details = prefab.effect.iter().map(|effect| &effect.detail);
            let unrun_trigger = details.chain(prefab.inline_details()).any(|detail| {
                matches!(detail, EffectDetail::Trigger(trigger) if !trigger.unread.is_empty())
            });
            let finder_shapeless =
                (prefab.finder.as_deref().into_iter().chain(shaped)).any(Finder::shapeless);
            let explosion_shapeless = prefab
                .explosion
                .as_ref()
                .is_some_and(|explosion| explosion.shape.is_none());
            let beam_shapeless = prefab
                .beam
                .as_ref()
                .is_some_and(|beam| beam.shape.is_none());
            let area_shapeless = prefab
                .area_effect
                .as_ref()
                .is_some_and(|area| area.shape.is_none());
            if finder_shapeless || explosion_shapeless || beam_shapeless || area_shapeless {
                shapeless.push(prefab.path.clone());
            }
            let unrun_inline = prefab.inline_details().any(|detail| match detail {
                EffectDetail::Pulse(pulse) => pulse.sits_aside(),
                EffectDetail::Random(random) => !random.runs_all(),
                EffectDetail::GrappleAttach(attach) => attach.takes_off,
                _ => false,
            });
            let creature = |path: &String| effects.get(path).is_some_and(|p| p.kind == CREATURE);
            // An impact's zone mob is its caster's, on its team, of rank 0 (f3, f4, f2), and takes
            // neither its caster's stats (f7) nor f9, whose use is UNKNOWN; a mob's ranked one is
            // its caster's and on its team, of any rank, its f7 taken.
            let unrun_impact = prefab.spawner.as_deref().is_some_and(|impact| {
                let ranked = mob && impact.spawn_type == super::NPC_RANKED;
                let zone = impact.spawn_type == NPC_ZONE && creature(&impact.prefab);
                let owned = impact.owned == [true; 2] && impact.field_9.is_empty();
                (zone && !(owned && impact.stats.is_empty() && impact.rank == 0))
                    || (ranked && creature(&impact.prefab) && !owned)
            });
            let unrun = match prefab.effect.as_ref().map(|effect| &effect.detail) {
                // Without f16 its expiry waits on its item's use, whose begin ends it first with
                // f2.
                Some(EffectDetail::SlotSwap(swap)) => {
                    let expires = prefab.effect.iter().any(|e| e.base.duration >= 0.0);
                    expires && !swap.ends_mid_use && !swap.ends_at_begin
                }
                Some(EffectDetail::Animation(play)) => {
                    ![GRAPH_MODE, NAMED_MODE].contains(&play.mode)
                }
                Some(EffectDetail::SlotHide(hide)) => !hide.hides,
                Some(EffectDetail::Polymorph(form)) => form.unread,
                Some(EffectDetail::Redirect(share)) => share.unread(),
                Some(EffectDetail::Leech(leech)) => leech.unread(),
                Some(EffectDetail::Reflect(reflect)) => reflect.unread(),
                Some(EffectDetail::JumpTrigger { field_1, .. }) => *field_1,
                Some(EffectDetail::SetEnergy(set)) => set.most >= 0,
                Some(EffectDetail::Aura(aura)) => aura.unread() || unpulsed.contains(&prefab.path),
                Some(EffectDetail::EnergyVfx { runs }) => *runs,
                // Its source's is not run; its parent's is a minion's swing's, its caster; a finder's turns what it finds.
                Some(EffectDetail::Taunt(taunt)) => {
                    ![super::Taunt::OWNER, super::Taunt::PARENT].contains(&taunt.taunter)
                }
                Some(EffectDetail::Drain(drain)) => {
                    let heals = drain.heals();
                    drain.takes_health() && !heals && !drained.contains(prefab.path.as_str())
                }
                Some(EffectDetail::Spawn(spawn)) => {
                    named.push((spawn.place.as_str(), &SPAWN_PLACES[..]));
                    // A zone spawn's mob takes neither its caster's stats nor its prefab (f17, f13).
                    let mob = spawn.spawn_type == NPC_ZONE && spawn.prefabs.iter().any(creature);
                    let unrun_mob = mob && (!spawn.stats.is_empty() || spawn.flags[3]);
                    let unrun_mods = !spawn.field_14.is_empty() && !runs_mods(spawn, effects);
                    let unrun_throw = spawn.throw.as_ref().is_some_and(|throw| !throw.runs());
                    let scatters = spawn.target.as_ref().is_some_and(|target| target.scatters);
                    unrun_mob || unrun_mods || unrun_throw || scatters
                }
                Some(EffectDetail::Random(random) | EffectDetail::RandomListener(random)) => {
                    !random.runs_all()
                }
                Some(EffectDetail::ShapedHit(hit)) => {
                    hit.hit.hit.block_damage > 0 && hit.blocks.is_none()
                }
                Some(EffectDetail::Renew(renew)) => renew.by_source,
                Some(EffectDetail::Resize { other_parts, .. }) => {
                    *other_parts || !taken.contains(prefab.path.as_str())
                }
                _ => false,
            };
            // A sponge's own 0x4E (its item, one, f14 set) is not run: what it drops when is
            // UNKNOWN. A net explosion's (its net, one) is the fishing's, its net back where it
            // caught nothing (`libretrv_world::nets`). A lootless minion's is read: it drops
            // nothing, as a walker's whose table names no item.
            let walks = prefab.behaviour.as_ref().is_some_and(Behaviour::walks);
            let empty = prefab.empty_table && walks && !mob;
            let lootless = prefab.is_minion() && (lootless.contains(prefab.path.as_str()) || empty);
            let table = prefab.has(super::DROP_TABLE_COMPONENT)
                && !prefab.has(super::SPONGE_COMPONENT)
                && !prefab.has(super::NET_CATCH_COMPONENT)
                && !lootless;
            let unrun_drop = (prefab.has(super::DROP_COMPONENT) || table)
                && !matches!(
                    prefab.effect.as_ref().map(|effect| &effect.detail),
                    Some(EffectDetail::Drop(drop)) if !drop.unread
                );
            // An ability entity's or a minion's that hides runs.
            let born = prefab.is_minion() || (prefab.effect.is_none() && prefab.kind != CREATURE);
            let born_hide = born && prefab.holder_hide.is_some_and(|own| own.hide.hides);
            let held_hide = prefab.has(super::HOLDER_HIDE_COMPONENT)
                && !born_hide
                && !matches!(
                    prefab.effect.as_ref().map(|effect| &effect.detail),
                    Some(EffectDetail::Apply(apply)) if !apply.held
                );
            // Health on an ability entity of no 0x0E is born without vitals, as trvd births it:
            // only a body gets a sheet (`Sim::spawn_at`).
            let unhurt = born && prefab.stats.is_none();
            let stray = !prefab.is_minion()
                && MINION_KINDS
                    .iter()
                    .filter(|kind| !(**kind == HEALTH && (prefab.is_body() || unhurt)))
                    .any(|kind| prefab.has(*kind));
            let unrun_beam = prefab.beam.as_deref().is_some_and(|beam| !beam.runs_all());
            let unrun_gate =
                throws_unrun(prefab, effects) && !turret_thrown.contains(prefab.path.as_str());
            let unrun_brain = (walks && walker_uses(prefab, effects).is_none())
                || (swings(prefab) && !runs_swing);
            let others = unrun
                || unrun_impact
                || unrun_gate
                || unrun_inline
                || unrun_beam
                || stray
                || held_hide
                || unrun_brain
                || unrun_drop;
            if others || unrun_trigger {
                unread.push(prefab.path.clone());
            }
            if let Some(behaviour) = &prefab.behaviour {
                named.push((behaviour.class.as_str(), &BRAIN_CLASSES[..]));
            }
            if let Some(class) = &prefab.brain_use {
                named.push((class.as_str(), &BRAIN_USES[..]));
            }
            let sequences = prefab.sequences.iter().filter_map(|s| s.condition.as_ref());
            let requirements = prefab.requirements.iter().flat_map(|r| &r.conditions);
            let mut conditions: Vec<&Condition> = sequences.chain(requirements).collect();
            while let Some(condition) = conditions.pop() {
                match condition {
                    Condition::Other(class)
                        if !NEVER_HOLDING
                            .iter()
                            .any(|(never, _)| never.eq_ignore_ascii_case(class)) =>
                    {
                        named.push((class.as_str(), &[]));
                    }
                    // Under a `setnone` one never holding would hold: none is let through.
                    Condition::SetNone(_) if !condition.is_read() => {
                        named.push(("setnone", &[]));
                    }
                    Condition::SetAll(inner) | Condition::SetAny(inner) => conditions.extend(inner),
                    _ => {}
                }
            }
        }
        let mut unknown_classes: Vec<String> = classes
            .into_iter()
            .filter(|class| !INLINE_EFFECT_CLASSES.contains(class))
            .map(str::to_owned)
            .collect();
        for (class, runs) in named {
            let run = runs.iter().any(|known| known.eq_ignore_ascii_case(class));
            if !run && !unknown_classes.iter().any(|c| c == class) {
                unknown_classes.push(class.to_owned());
            }
        }
        for finder in finders {
            let named = [finder.source.as_str(), finder.sort.as_str()]
                .into_iter()
                .chain(finder.filter.nodes().into_iter().map(super::Filter::name));
            let unrun = finder.unrun().into_iter();
            let unknown = |class: &&str| finder_class(class).is_none();
            for class in named.filter(unknown).chain(unrun) {
                if !unknown_classes.iter().any(|c| c == class) {
                    unknown_classes.push(class.to_owned());
                }
            }
        }
        // An item's own 0x12A skips a missing entry too (FACT `FUN_1406cf620`).
        let worn = ability
            .worn_effects()
            .map_or(&[][..], |worn| &worn.effects[..]);
        let skips = |path: &String| {
            let own = worn.contains(path);
            (own || !started.contains(path)) && listed_only(&reach, path, own)
        };
        let (mut skipped, missing): (Vec<String>, _) =
            reach.absent.iter().cloned().partition(skips);
        // A 0x2A6's entry the install lacks gives nothing when drawn (FACT `FUN_140797620`).
        let drawn = reach.prefabs.iter().flat_map(|prefab| prefab.drawn_apart());
        for (entry, _) in drawn {
            if effects.get(entry).is_none() && !skipped.contains(entry) {
                skipped.push(entry.clone());
            }
        }
        Self {
            use_kind: ability.kind.component(),
            kinds: kinds
                .iter()
                .map(|&kind| (kind, KindList::of(kind)))
                .collect(),
            missing,
            skipped,
            unreadable: reach.unreadable,
            shapeless,
            unknown_classes,
            unread,
        }
    }

    /// Whether the engine can run all of it (module docs).
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.use_kind.is_some_and(|kind| RUN_USES.contains(&kind)) && self.chain_ready()
    }

    /// Whether the engine can run all of it but its use (module docs; [`Readiness::of_chain`]).
    #[must_use]
    pub fn chain_ready(&self) -> bool {
        self.unknown().next().is_none()
            && self.missing.is_empty()
            && self.unreadable.is_empty()
            && self.shapeless.is_empty()
            && self.unknown_classes.is_empty()
            && self.unread.is_empty()
    }

    /// The kinds in no list, in order.
    pub fn unknown(&self) -> impl Iterator<Item = u64> + '_ {
        self.kinds
            .iter()
            .filter(|(_, list)| **list == KindList::Unknown)
            .map(|(kind, _)| *kind)
    }
}

/// An ability item and its use (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AbilityUse {
    /// Its path ([`prefab_key`]).
    pub path: String,
    /// Its components, in file order.
    pub components: Vec<u64>,
    /// 0x82 f0: the bar slot type it equips to ([`super::slot_type`]; 17 a class's basic
    /// attack), `None` without one.
    pub slot_type: Option<i64>,
    /// Its use.
    pub kind: UseKind,
    /// 0x146: what it spawns (the summon's icicle).
    pub spawner: Option<Spawner>,
    /// 0x1B0: how it picks its targets.
    pub finder: Option<Finder>,
    /// 0x382 f0: its named modifiers, in file order.
    pub modifiers: Vec<NamedModifier>,
    /// Every `DamageParameters` of its own components ([`super::DAMAGE_PARAMETERS`]).
    pub hits: Vec<(u64, u64, DamageParameters)>,
    /// 0x144 s1.f0: the slot type it plays, when it has one ([`Picker`]).
    pub plays: Option<i64>,
    /// 0x144 s1.f1: a picker's own cooldown in seconds, started at its begin (FACT
    /// `FUN_1406e5610`); s1.f2 is not read (UNKNOWN).
    pub pick_cooldown: f64,
    /// A 0x12A beside a 0x6C or a 0x10E and no other use: the list it wears while it is equipped,
    /// the other its use (FACT `FUN_1406cf9b0`, `FUN_1407bb580`; a flask's, `FUN_1406cf620`, which
    /// wears any equipped item's 0x12A; [`AbilityUse::worn_effects`]).
    pub worn_list: Option<ItemEffects>,
    /// 0x174: the charges it shows, from its holder's fuel pool ([`ItemCharges`]).
    pub charges: Option<ItemCharges>,
    /// 0xD4 f0: its tags.
    pub tags: Vec<String>,
    /// 0x9A s0 f0: the NPC prefab that follows its wearer ([`prefab_key`]).
    pub familiar: Option<String>,
    /// 0x1DE: its own requirements ([`REQUIREMENTS_COMPONENT`]).
    pub requirements: Requirements,
}

impl AbilityUse {
    /// The name of the modifier of its cost (FACT).
    pub const USE_COST: &'static str = "useCost";
    /// The name of the modifier of its cooldown (FACT).
    pub const COOLDOWN: &'static str = "cooldown";

    /// Reads the ability item `data` at `path`; `None` when it is not an entity.
    #[must_use]
    pub fn read(path: &str, data: &[u8]) -> Option<Self> {
        let entity = binfab::parse_entity(data).ok()?;
        let components: Vec<u64> = entity.components.iter().map(|(kind, _)| *kind).collect();
        let doc = |kind: u64| entity.component(kind).map(binfab::parse_sections);
        let section = |kind: u64, index: usize| {
            doc(kind)
                .and_then(|doc| doc.sections.get(index).cloned())
                .unwrap_or_default()
        };
        // A melee use and a picker's 0x144 yield to any other use the engine begins, wherever they
        // stand in the file, and a dash keeps its place among the rest; a 0x12A beside a melee or
        // a self-cast and no other use is worn beside it.
        let (melee, picks) = (super::MELEE_COMPONENT, super::VARIANT_COMPONENT);
        let first = |later: &[u64]| {
            let used = |kind: &u64| RUN_USES.contains(kind) && !later.contains(kind);
            components.iter().copied().find(used)
        };
        let alone = |used: &u64| {
            [*used, ITEM_EFFECTS_USE]
                .iter()
                .all(|k| components.contains(k))
                && !components.contains(&picks)
                && first(&[*used, picks, DASH_COMPONENT, ITEM_EFFECTS_USE]).is_none()
        };
        let worn_beside = [melee, SELF_CAST_USE].into_iter().find(alone);
        let use_kind = worn_beside
            .or_else(|| first(&[melee, picks, DASH_COMPONENT]))
            .or_else(|| components.contains(&melee).then_some(melee))
            .or_else(|| {
                components.iter().copied().find(|kind| {
                    !ITEM_COMPONENTS.contains(kind) && KindList::of(*kind) != KindList::Passive
                })
            });
        let kind = match use_kind {
            Some(SHOOTER_USE) => UseKind::Shooter(Shooter::read(&section(SHOOTER_USE, 1))),
            Some(FAN_USE) => UseKind::Fan(Fan::read(&section(FAN_USE, 1), &section(FAN_USE, 2))),
            Some(MULTISHOT_USE) => UseKind::Multishot(Multishot::read(
                &section(MULTISHOT_USE, 1),
                &section(MULTISHOT_USE, 2),
            )),
            Some(CHARGED_USE) => UseKind::Charged(Charged::read(&section(CHARGED_USE, 1))),
            Some(BLAST_LEAP_USE) => {
                UseKind::BlastLeap(BlastLeap::read(&section(BLAST_LEAP_USE, 1)))
            }
            Some(SUMMON_USE) => UseKind::Summon(Summon::read(&section(SUMMON_USE, 1))),
            Some(SELF_CAST_USE) => UseKind::SelfCast(SelfCast::read(&section(SELF_CAST_USE, 1))),
            Some(ITEM_EFFECTS_USE) => {
                UseKind::ItemEffects(ItemEffects::read(&section(ITEM_EFFECTS_USE, 0)))
            }
            Some(kind @ (THROWER_USE | NET_USE)) => {
                UseKind::Thrower(Thrower::read(&section(kind, 1)))
            }
            Some(CHARGED_THROW_USE) => {
                let throw = Thrower::read(&section(CHARGED_THROW_USE, 1));
                let charge = ThrowCharge::read(&section(CHARGED_THROW_USE, 2), &throw.bullet);
                UseKind::Thrower(Thrower {
                    charge: Some(charge),
                    ..throw
                })
            }
            Some(LAUNCHER_USE) => UseKind::Launcher(Launcher::read(&section(LAUNCHER_USE, 1))),
            Some(super::MELEE_COMPONENT) => {
                UseKind::Melee(Melee::read(&section(super::MELEE_COMPONENT, 1)))
            }
            Some(FUEL_PICK_USE) => UseKind::FuelPick(FuelPick::read(&section(FUEL_PICK_USE, 1))),
            Some(DASH_COMPONENT)
                if whole(&section(DASH_COMPONENT, 1), 16) == Some(TELEPORT_MOVEMENT) =>
            {
                UseKind::Dash(Dash::read(&section(DASH_COMPONENT, 1)))
            }
            Some(DASH_COMPONENT)
                if whole(&section(DASH_COMPONENT, 1), 16).unwrap_or(0) == CHARGE_MOVEMENT =>
            {
                UseKind::Rush(Rush::read(&section(DASH_COMPONENT, 1)))
            }
            Some(DASH_COMPONENT)
                if whole(&section(DASH_COMPONENT, 1), 16) == Some(LEAP_MOVEMENT) =>
            {
                UseKind::Leap(LeapUse::read(&section(DASH_COMPONENT, 1)))
            }
            Some(CHANNEL_USE) => UseKind::Channel(ChannelUse::read(&section(CHANNEL_USE, 1))),
            Some(BREATH_USE) => UseKind::Breath(Breath::read(&section(BREATH_USE, 1))),
            Some(BLINK_USE) => UseKind::Blink(Blink::read(&section(BLINK_USE, 1))),
            Some(GRAPPLE_USE) => UseKind::Grapple(Grapple::read(&section(GRAPPLE_USE, 1))),
            Some(ANIMATED_USE) => UseKind::Animated(Animated::read(&section(ANIMATED_USE, 1))),
            Some(other) => UseKind::Other(other),
            None => UseKind::None,
        };
        let hits = hits_of(&entity);
        // f0 is a map (the schema); its keys are not read, so any keyed form will do.
        let named = doc(NAMED_MODIFIERS_COMPONENT)
            .and_then(|doc| doc.sections.first().cloned())
            .unwrap_or_default();
        let entries: Vec<&Value<'_>> = match named.get(0) {
            Some(Value::Map { entries, .. } | Value::IntMap { entries, .. }) => {
                entries.iter().map(|(_, entry)| entry).collect()
            }
            Some(Value::StringMap { entries, .. }) => {
                entries.iter().map(|(_, entry)| entry).collect()
            }
            _ => Vec::new(),
        };
        let modifiers = entries
            .into_iter()
            .filter_map(|entry| entry.as_sections()?.first())
            .map(NamedModifier::read)
            .collect();
        Some(Self {
            path: prefab_key(path),
            slot_type: whole(&section(0x82, 0), 0),
            kind,
            spawner: doc(super::SPAWNER_COMPONENT)
                .map(|doc| Spawner::read(doc.sections.first().unwrap_or(&Object::default()))),
            finder: doc(super::FINDER_COMPONENT)
                .map(|doc| Finder::read(doc.sections.first().unwrap_or(&Object::default()))),
            modifiers,
            hits,
            familiar: doc(FAMILIAR_USE)
                .and_then(|doc| Some(prefab_key(doc.sections.first()?.str(0)?))),
            plays: doc(super::VARIANT_COMPONENT)
                .map(|_| whole(&section(super::VARIANT_COMPONENT, 1), 0).unwrap_or(0)),
            pick_cooldown: double(&section(super::VARIANT_COMPONENT, 1), 1).unwrap_or(0.0),
            worn_list: worn_beside.map(|_| ItemEffects::read(&section(ITEM_EFFECTS_USE, 0))),
            charges: doc(ITEM_CHARGES_COMPONENT)
                .map(|_| ItemCharges::read(&section(ITEM_CHARGES_COMPONENT, 0))),
            tags: strings(&section(super::TAGS_COMPONENT, 0), 0),
            requirements: Requirements::read(&section(REQUIREMENTS_COMPONENT, 0)),
            components,
        })
    }

    /// The 0x12A list it wears while it is equipped: its use's, or the one beside its melee or its
    /// self-cast.
    #[must_use]
    pub fn worn_effects(&self) -> Option<&ItemEffects> {
        match &self.kind {
            UseKind::ItemEffects(worn) => Some(worn),
            _ => self.worn_list.as_ref(),
        }
    }

    /// Whether its use consumes one of its charges: a self-cast with f10 on an item with a 0x174
    /// (a flask; `libretrv_world::flask`). The other 0x10E with f10, the bag items, are not charged.
    #[must_use]
    pub fn consumes_charges(&self) -> bool {
        let consumes = matches!(&self.kind, UseKind::SelfCast(cast) if cast.consumes);
        consumes && self.charges.is_some()
    }

    /// Its fuel picker, when it is one.
    #[must_use]
    pub fn fuel_pick(&self) -> Option<&FuelPick> {
        match &self.kind {
            UseKind::FuelPick(pick) => Some(pick),
            _ => None,
        }
    }

    /// The named modifier `name` ([`AbilityUse::USE_COST`], [`AbilityUse::COOLDOWN`]), if it
    /// has one.
    #[must_use]
    pub fn modifier(&self, name: &str) -> Option<&NamedModifier> {
        self.modifiers.iter().find(|modifier| modifier.name == name)
    }

    /// A melee use's own hit, its 0x6C's f0.
    #[must_use]
    pub fn melee_hit(&self) -> Option<&DamageParameters> {
        if !matches!(self.kind, UseKind::Melee(_)) {
            return None;
        }
        let own = |(kind, field, _): &&(u64, u64, DamageParameters)| {
            (*kind, *field) == (super::MELEE_COMPONENT, 0)
        };
        self.hits.iter().find(own).map(|(.., hit)| hit)
    }

    /// Whether it reaches only what its melee's own hit puts on, its f16 and f20, which a strike
    /// runs, and what it wears (module docs).
    fn melee_reaches_own(&self) -> bool {
        let worn = self.worn_list.iter().flat_map(|worn| &worn.effects);
        let own = |path: &&str| {
            (self.melee_hit()).is_some_and(|hit| hit.on_hit == *path || hit.second_effect == *path)
                || worn.clone().any(|effect| effect == path)
        };
        self.reaches().iter().all(own)
    }

    /// The prefabs its use names (module docs).
    #[must_use]
    pub fn reaches(&self) -> Vec<&str> {
        let mut out: Vec<&str> = match &self.kind {
            UseKind::Shooter(shooter)
            | UseKind::Fan(Fan { shooter, .. })
            | UseKind::Multishot(Multishot { shooter, .. }) => {
                shooter.bullets.iter().map(String::as_str).collect()
            }
            UseKind::Charged(charge) => charge.tiers.values().map(|t| t.bullet.as_str()).collect(),
            UseKind::Breath(breath) => breath.tiers.values().map(|t| t.shot.as_str()).collect(),
            UseKind::BlastLeap(leap) => {
                let effects = leap.effects.iter().map(String::as_str);
                std::iter::once(leap.explosion.as_str())
                    .chain(effects)
                    .collect()
            }
            UseKind::SelfCast(cast) => cast.effects.iter().map(String::as_str).collect(),
            UseKind::Thrower(throw) => {
                let tiers = throw.charge.iter().flat_map(|charge| charge.tiers.values());
                let tiers = tiers.map(|tier| tier.projectile.as_str());
                std::iter::once(throw.bullet.as_str())
                    .chain(tiers)
                    .collect()
            }
            UseKind::Launcher(launcher) => vec![launcher.bullet.as_str()],
            UseKind::Grapple(grapple) => vec![grapple.hook.as_str()],
            // A dash's, a charge's and a channel's hit is among its hits, and what it wears below.
            UseKind::Summon(_)
            | UseKind::ItemEffects(_)
            | UseKind::Melee(_)
            | UseKind::FuelPick(_)
            | UseKind::Dash(_)
            | UseKind::Rush(_)
            | UseKind::Leap(_)
            | UseKind::Channel(_)
            | UseKind::Blink(_)
            | UseKind::Animated(_)
            | UseKind::Other(_)
            | UseKind::None => Vec::new(),
        };
        out.extend(
            self.worn_effects()
                .iter()
                .flat_map(|w| &w.effects)
                .map(String::as_str),
        );
        if let Some(spawner) = &self.spawner {
            out.push(&spawner.prefab);
            out.extend(spawner.field_9.iter().map(String::as_str));
        }
        out.extend(
            self.hits
                .iter()
                .flat_map(|(_, _, hit)| [hit.on_hit.as_str(), hit.second_effect.as_str()]),
        );
        out.retain(|path| !path.is_empty());
        out
    }
}

/// What using an ability does (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub enum UseKind {
    /// 0xBA.
    Shooter(Shooter),
    /// 0x2FC.
    Fan(Fan),
    /// 0x7E0.
    Multishot(Multishot),
    /// 0xBE.
    Charged(Charged),
    /// 0xC8.
    BlastLeap(BlastLeap),
    /// 0x16E.
    Summon(Summon),
    /// 0x10E.
    SelfCast(SelfCast),
    /// 0x12A.
    ItemEffects(ItemEffects),
    /// 0x72.
    Thrower(Thrower),
    /// 0x222.
    Launcher(Launcher),
    /// 0x6C.
    Melee(Melee),
    /// 0x1D0.
    FuelPick(FuelPick),
    /// 0x78 of [`TELEPORT_MOVEMENT`].
    Dash(Dash),
    /// 0x78 of [`CHARGE_MOVEMENT`].
    Rush(Rush),
    /// 0x78 of [`LEAP_MOVEMENT`]; a 0x78 of another movement is an
    /// [`UseKind::Other`].
    Leap(LeapUse),
    /// 0x184.
    Channel(ChannelUse),
    /// 0x198.
    Breath(Breath),
    /// 0xE6.
    Blink(Blink),
    /// 0x27C.
    Grapple(Grapple),
    /// 0x14E.
    Animated(Animated),
    /// A use not read in detail: its component.
    Other(u64),
    /// No use component.
    #[default]
    None,
}

impl UseKind {
    /// Its component, `None` for no use.
    #[must_use]
    pub fn component(&self) -> Option<u64> {
        match self {
            Self::Shooter(_) => Some(SHOOTER_USE),
            Self::Fan(_) => Some(FAN_USE),
            Self::Multishot(_) => Some(MULTISHOT_USE),
            Self::Charged(_) => Some(CHARGED_USE),
            Self::BlastLeap(_) => Some(BLAST_LEAP_USE),
            Self::Summon(_) => Some(SUMMON_USE),
            Self::SelfCast(_) => Some(SELF_CAST_USE),
            Self::ItemEffects(_) => Some(ITEM_EFFECTS_USE),
            Self::Thrower(Thrower {
                charge: Some(_), ..
            }) => Some(CHARGED_THROW_USE),
            Self::Thrower(_) => Some(THROWER_USE),
            Self::Launcher(_) => Some(LAUNCHER_USE),
            Self::Melee(_) => Some(super::MELEE_COMPONENT),
            Self::FuelPick(_) => Some(FUEL_PICK_USE),
            Self::Dash(_) | Self::Rush(_) | Self::Leap(_) => Some(DASH_COMPONENT),
            Self::Channel(_) => Some(CHANNEL_USE),
            Self::Breath(_) => Some(BREATH_USE),
            Self::Blink(_) => Some(BLINK_USE),
            Self::Grapple(_) => Some(GRAPPLE_USE),
            Self::Animated(_) => Some(ANIMATED_USE),
            Self::Other(kind) => Some(*kind),
            Self::None => None,
        }
    }
}

/// The shooter 0xBA (s1; FACT, the note's section 4.1), each field at the schema's default when
/// left out.
#[derive(Debug, Clone, PartialEq)]
pub struct Shooter {
    /// Field 0: the bullet's speed, times stat 27 (FACT `FUN_14078e3e0`).
    pub speed: f32,
    /// Field 1: the bullet's life in seconds, its 0xAE f2 (FACT, asm at `0x14078e6f2`).
    pub life: f32,
    /// Field 3: the energy a shot costs; one of 0 never blocks (FACT `FUN_14078d640`).
    pub cost: i64,
    /// Field 5: the animation state it plays (`ranged_shoot`).
    pub state: String,
    /// Field 8: the bullet prefabs.
    pub bullets: Vec<String>,
    /// Field 10 (default true): a live loop may be interrupted (FACT `FUN_14078d440`).
    pub interruptible: bool,
    /// Field 11's `ModDataGroup` f0: the shooter's modifiers from its begin to its end, with the
    /// item as source (OBSERVED: the Boomeranger's ×0.8 `basic_shoot`).
    pub cast_modifiers: Vec<Modifier>,
    /// Field 13 (default true): it shoots for as long as the button is held (FACT
    /// `FUN_14078ecd0`).
    pub keep_shooting: bool,
    /// Field 15: the fuel type each shot spends after its bullet, 0 for none
    /// ([`Shooter::fuel_spend`]).
    pub fuel_type: u32,
    /// Field 16: what it spends, −1 all of it.
    pub fuel_amount: f32,
    /// Field 17: its bullets pierce bodies, 0x40E in their 0xAE f7 (FACT `FUN_14078e3e0`;
    /// [`Shooter::pierce`]).
    pub pierces_bodies: bool,
    /// Field 18: its bullets pierce blocks, bit 0 of their 0xAE f7 (as
    /// [`Shooter::pierces_bodies`]).
    pub pierces_terrain: bool,
    /// Field 19: its cooldown in seconds at the begin.
    pub cooldown: f64,
    /// Field 24: the bone the shot leaves from (`VFX_shoot`).
    pub bone: String,
    /// Field 26: a creature's aim leads its target by the target's velocity times this (FACT
    /// `FUN_14078d860`).
    pub lead: f32,
    /// Field 28 (default 1): its cooldown's charges, f19's (FACT `FUN_14078ecd0` →
    /// `FUN_14065ca10`) and the 0.5 s one it starts when another ability interrupts its live loop
    /// (FACT `FUN_14078ddc0`, the note's section 3.5).
    pub charges: i64,
}

impl Shooter {
    /// The bodies a pierce of [`Shooter::pierces_bodies`] passes (FACT `FUN_14078e3e0`).
    pub const PIERCES_BODIES: i64 = 0x40E;
    /// The blocks' bit of a pierce (FACT `FUN_14078e3e0`, `FUN_1407842c0`).
    pub const PIERCES_TERRAIN: i64 = 1;

    pub(super) fn read(object: &Object<'_>) -> Self {
        Self {
            speed: float(object, 0).unwrap_or(0.0),
            life: float(object, 1).unwrap_or(0.0),
            cost: whole(object, 3).unwrap_or(0),
            state: text(object, 5),
            bullets: paths(object, 8),
            interruptible: boolean(object, 10, true),
            cast_modifiers: mod_group(object, 11),
            keep_shooting: boolean(object, 13, true),
            fuel_type: (whole(object, 15).and_then(|kind| u32::try_from(kind).ok())).unwrap_or(0),
            fuel_amount: float(object, 16).unwrap_or(0.0),
            pierces_bodies: boolean(object, 17, false),
            pierces_terrain: boolean(object, 18, false),
            cooldown: double(object, 19).unwrap_or(0.0),
            bone: text(object, 24),
            lead: float(object, 26).unwrap_or(0.0),
            charges: whole(object, 28).unwrap_or(1),
        }
    }

    /// The factor its f11 puts on its shooter's MovementSpeed from its begin to its end, when that
    /// is all f11 holds: one MovementSpeed multiply (a floating eye's ×0.6, FACT the install), as
    /// a swing's f19 ([`super::BrainSwing::slow`]).
    #[must_use]
    pub fn slow(&self) -> Option<f32> {
        match self.cast_modifiers.as_slice() {
            [one]
                if one.stat == super::melee::MOVEMENT_SPEED
                    && one.op == NamedModifier::MULTIPLY =>
            {
                Some(one.amount)
            }
            _ => None,
        }
    }

    /// The fuel each shot spends after its bullet, f15's type by f16 as it is, so −1 empties it
    /// (FACT `FUN_14078d6f0`, `FUN_1406dbbc0`); `None` for type 0.
    #[must_use]
    pub fn fuel_spend(&self) -> Option<(u32, f32)> {
        (self.fuel_type != 0).then_some((self.fuel_type, self.fuel_amount))
    }

    /// Its bullets' 0xAE f7, which the shot writes over their prefab's (FACT `FUN_14078e3e0`).
    #[must_use]
    pub fn pierce(&self) -> i64 {
        pierce(self.pierces_bodies, self.pierces_terrain)
    }
}

/// A shot's 0xAE f7 from whether it pierces bodies and blocks ([`Shooter::pierce`],
/// [`Charged::pierce`]).
fn pierce(bodies: bool, terrain: bool) -> i64 {
    let mut pierce = 0;
    if bodies {
        pierce |= Shooter::PIERCES_BODIES;
    }
    if terrain {
        pierce |= Shooter::PIERCES_TERRAIN;
    }
    pierce
}

impl Default for Shooter {
    /// Each field at the schema's default.
    fn default() -> Self {
        Self::read(&Object::default())
    }
}

/// The charged shooter 0xBE (s1; FACT, its fields `FUN_140643850`, its begin `FUN_1406434c0`, its
/// tick `FUN_140643670`, its shot `FUN_140642460`): held from its begin at the tier of key 0, it
/// steps to each next key whose percent the share of f8 held reaches, and its shot fires the tier
/// it is at. Each field at the schema's default when left out; the sounds, animations and bone (f1
/// to f5, f9) are the client's.
#[derive(Debug, Clone, PartialEq)]
pub struct Charged {
    /// f0: its tiers by key. With none at key 0 its shot fires nothing and its client draws nothing
    /// (FACT `FUN_140642460`), which trvd cannot tell, so such a use is not ready.
    pub tiers: BTreeMap<u64, ChargeTier>,
    /// f8 (default 1): the seconds held to a full charge; 0 or below is full at once.
    pub full: f32,
    /// f10's `ModDataGroup` f0: its user's modifiers from its begin to its end, the item as source.
    pub cast_modifiers: Vec<Modifier>,
    /// f11: its bullets pierce bodies, [`Shooter::PIERCES_BODIES`] in their 0xAE f7.
    pub pierces_bodies: bool,
    /// f12: its bullets pierce blocks, [`Shooter::PIERCES_TERRAIN`] in their 0xAE f7.
    pub pierces_terrain: bool,
    /// f13 (default true): its bullets meet bodies, 0x40F in their 0xAE f6, else 1.
    pub meets_bodies: bool,
    /// f14: its cooldown in seconds, from its shot.
    pub cooldown: f64,
    /// f15: the effect the client plays when the cooldown ends (INFERRED from the field order, as
    /// a 0x10E's f4 and f13; empty on every install 0xBE).
    pub cooldown_vfx: String,
    /// f16: the sound the client plays when the cooldown ends (INFERRED, as f15).
    pub cooldown_sound: String,
}

/// A tier of a [`Charged`], a `ChargedShot` (FACT `FUN_140643b10`); its effects and sounds (f4 to
/// f7) are the client's.
#[derive(Debug, Clone, PartialEq)]
pub struct ChargeTier {
    /// f0: the percent of a full charge that reaches it from the tier before.
    pub percent: f32,
    /// f1: its bullet ([`prefab_key`]).
    pub bullet: String,
    /// f2: its bullet's speed, times stat 27.
    pub speed: f32,
    /// f3: the energy its shot spends, cut to a whole number, while its user's is above 0; a use
    /// with one above 0 needs energy to begin (FACT `FUN_1406420b0`, `FUN_140642460`).
    pub energy: f32,
}

impl Charged {
    fn read(object: &Object<'_>) -> Self {
        let entries = match object.get(0) {
            Some(Value::Map { entries, .. } | Value::IntMap { entries, .. }) => entries.as_slice(),
            _ => &[],
        };
        let tiers = entries.iter().filter_map(|(key, tier)| {
            let tier = tier.as_object().or_else(|| tier.as_sections()?.first())?;
            let tier = ChargeTier {
                percent: float(tier, 0).unwrap_or(0.0),
                bullet: prefab_key(&text(tier, 1)),
                speed: float(tier, 2).unwrap_or(0.0),
                energy: float(tier, 3).unwrap_or(0.0),
            };
            Some((*key, tier))
        });
        Self {
            tiers: tiers.collect(),
            full: float(object, 8).unwrap_or(1.0),
            cast_modifiers: mod_group(object, 10),
            pierces_bodies: boolean(object, 11, false),
            pierces_terrain: boolean(object, 12, false),
            meets_bodies: boolean(object, 13, true),
            cooldown: double(object, 14).unwrap_or(0.0),
            cooldown_vfx: text(object, 15),
            cooldown_sound: text(object, 16),
        }
    }

    /// The tier a shot `held` seconds after its begin fires, with its key (FACT `FUN_140643670`):
    /// from key 0, each next key whose percent the share of f8 held, 0 to 100, reaches; with f8 at
    /// 0 or below, 100. `None` without a tier at key 0.
    #[must_use]
    pub fn tier_at(&self, held: f32) -> Option<(u64, &ChargeTier)> {
        climb(&self.tiers, |tier| tier.percent, self.full, held)
    }

    /// The most energy a tier spends: above 0, a begin needs energy above 0 (FACT
    /// `FUN_1406420b0`).
    #[must_use]
    pub fn cost(&self) -> f32 {
        self.tiers
            .values()
            .map(|tier| tier.energy)
            .fold(0.0, f32::max)
    }

    /// Its bullets' 0xAE f7, which its shot writes as a shooter's does (FACT `FUN_140642460`).
    #[must_use]
    pub fn pierce(&self) -> i64 {
        pierce(self.pierces_bodies, self.pierces_terrain)
    }
}

/// The tier of `tiers` a hold of `held` seconds reaches, with its key, `percent` each tier's f0
/// (FACT `FUN_140643670` and `FUN_14063c930`, one rule): from key 0, each next key whose percent
/// the share of `full` held, 0 to 100, reaches; with `full` at 0 or below, 100. `None` without a
/// tier at key 0.
fn climb<T>(
    tiers: &BTreeMap<u64, T>,
    percent: impl Fn(&T) -> f32,
    full: f32,
    held: f32,
) -> Option<(u64, &T)> {
    let share = if full > 0.0 {
        (held / full).clamp(0.0, 1.0) * 100.0
    } else {
        100.0
    };
    let mut at = (0, tiers.get(&0)?);
    while let Some(next) = tiers.get(&(at.0 + 1)).filter(|t| percent(t) <= share) {
        at = (at.0 + 1, next);
    }
    Some(at)
}

/// A charged throw 0x2F8's s2 (FACT `FUN_14063cae0`, its tick `FUN_14063c930`): held from its begin at the tier of key 0, it climbs as a [`Charged`] does until it
/// throws, and its throw is that tier's. f2, the bone its charge plays at, is the client's.
#[derive(Debug, Clone, PartialEq)]
pub struct ThrowCharge {
    /// f0: its tiers (`ChargedThrow`) by key.
    pub tiers: BTreeMap<u64, ThrowTier>,
    /// f1 (default 1): the seconds held to a full charge; 0 or below is full at once.
    pub full: f32,
}

/// A tier of a [`ThrowCharge`] (FACT, its throw's slots 27 and 29 to 31 of `FUN_14063be40`); its
/// sounds and effects (f5 to f8) are the client's.
#[derive(Debug, Clone, PartialEq)]
pub struct ThrowTier {
    /// f0: the percent of a full charge that reaches it from the tier before.
    pub percent: f32,
    /// f1: its projectile, the thrower's f0 when empty (FACT `FUN_14063c770`).
    pub projectile: String,
    /// f2 (default 15): its throw's speed, times its direction.
    pub speed: f32,
    /// f3 (default −10): the gravity set on its projectile.
    pub gravity: f32,
    /// f4 (default 10): the energy its throw spends, cut to a whole number, while its user's is
    /// above 0, through no modifier (FACT `FUN_14063c4e0`).
    pub energy: f32,
}

impl ThrowCharge {
    /// Reads s2, a tier's empty f1 standing for the thrower's `bullet`.
    fn read(object: &Object<'_>, bullet: &str) -> Self {
        let entries = match object.get(0) {
            Some(Value::Map { entries, .. } | Value::IntMap { entries, .. }) => entries.as_slice(),
            _ => &[],
        };
        let tiers = entries.iter().filter_map(|(key, tier)| {
            let tier = tier.as_object().or_else(|| tier.as_sections()?.first())?;
            let projectile = Some(text(tier, 1)).filter(|own| !own.is_empty());
            let tier = ThrowTier {
                percent: float(tier, 0).unwrap_or(0.0),
                projectile: projectile.map_or_else(|| bullet.to_owned(), |own| prefab_key(&own)),
                speed: float(tier, 2).unwrap_or(15.0),
                gravity: float(tier, 3).unwrap_or(-10.0),
                energy: float(tier, 4).unwrap_or(10.0),
            };
            Some((*key, tier))
        });
        Self {
            tiers: tiers.collect(),
            full: float(object, 1).unwrap_or(1.0),
        }
    }

    /// The tier a throw `held` seconds after its begin throws, with its key, by the climb of
    /// [`Charged::tier_at`]; `None` without a tier at key 0, when the throw is the thrower's own
    /// (FACT `FUN_14063c770`).
    #[must_use]
    pub fn tier_at(&self, held: f32) -> Option<(u64, &ThrowTier)> {
        climb(&self.tiers, |tier| tier.percent, self.full, held)
    }
}

/// The familiar breath 0x198 (s1; FACT `FUN_140658dc0`, `FUN_140658870`, `FUN_140658390`): a tap whose client sends `SetProjectileOriginAndFire` at once; the tier
/// its holder's fuel of f7 reaches fires its shot, if it has one, and spends f8 of that fuel. Each
/// field at the schema's default when left out; f1 and f3, the tiers' f1, f2, f4, f5 and f7 (the
/// familiar's glow, animation, effects and sounds) and f9 are its client's.
#[derive(Debug, Clone, PartialEq)]
pub struct Breath {
    /// f0: its tiers (`FamiliarInfo`) by key.
    pub tiers: BTreeMap<u64, BreathTier>,
    /// f5: the familiar's bone its shot's origin stands off by; empty, none.
    pub bone: String,
    /// f6: the health a fire costs (FACT `FUN_140658280`), which the engine does not run.
    pub health_cost: f32,
    /// f7: the fuel type its tiers read.
    pub fuel_type: i64,
    /// f8: the fuel a shot spends; −1 empties the pool.
    pub spend: f32,
}

/// A tier of a [`Breath`], a `FamiliarInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct BreathTier {
    /// f0: the fuel it needs.
    pub need: f32,
    /// f3: its shot ([`prefab_key`]); empty, none.
    pub shot: String,
    /// f6: its shot's speed.
    pub speed: f32,
}

impl Breath {
    fn read(object: &Object<'_>) -> Self {
        let entries = match object.get(0) {
            Some(Value::Map { entries, .. } | Value::IntMap { entries, .. }) => entries.as_slice(),
            _ => &[],
        };
        let tiers = entries.iter().filter_map(|(key, tier)| {
            let tier = tier.as_object().or_else(|| tier.as_sections()?.first())?;
            let tier = BreathTier {
                need: float(tier, 0).unwrap_or(0.0),
                shot: prefab_key(&text(tier, 3)),
                speed: float(tier, 6).unwrap_or(0.0),
            };
            Some((*key, tier))
        });
        Self {
            tiers: tiers.collect(),
            bone: text(object, 5),
            health_cost: float(object, 6).unwrap_or(0.0),
            fuel_type: whole(object, 7).unwrap_or(0),
            spend: float(object, 8).unwrap_or(0.0),
        }
    }

    /// The tier a pool of `fuel` fires, with its key: the last whose need it meets (FACT
    /// `FUN_140658870`).
    #[must_use]
    pub fn tier(&self, fuel: f32) -> Option<(u64, &BreathTier)> {
        let tier = self.tiers.iter().rfind(|(_, tier)| tier.need <= fuel);
        tier.map(|(key, tier)| (*key, tier))
    }

    /// Whether it holds what the engine does not run: a health cost, an origin at a familiar's
    /// bone, a fuel type no pool has, or no tier an empty pool fires, which its client plays and
    /// trvd cannot tell (ours).
    #[must_use]
    pub fn unread(&self) -> bool {
        let lowest = self.tiers.values().any(|tier| tier.need == 0.0);
        let no_pool = u32::try_from(self.fuel_type).is_err();
        self.health_cost != 0.0 || !self.bone.is_empty() || no_pool || !lowest
    }
}

/// The blast leap 0xC8 (s1; FACT, its begin `FUN_14061fea0`, its tick `FUN_140620090`, its blast
/// `FUN_14061f7b0`): its begin spends f8, starts f16 and puts f13 on its user, f12 on it until its
/// end; f6 seconds after its begin its own client lifts itself at f9 and the f4 explosion spawns on
/// the ground below, or with f17 at its user. Each field at the schema's default when left out; the
/// effects, sounds and animation (f3, f5, f7, f10, f11, f14) are the client's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlastLeap {
    /// f4: the explosion its blast spawns ([`prefab_key`]).
    pub explosion: String,
    /// f6: the seconds from its begin to its blast.
    pub delay: f32,
    /// f8: the energy its begin spends while its user's is above 0, or at any energy with f18, a
    /// negative one a gain (FACT `FUN_14061f6c0`).
    pub cost: i64,
    /// f9: the vertical speed its own client sets at the blast, which trvd does not send.
    pub lift: f32,
    /// f12's `ModDataGroup` f0: its user's modifiers from its begin to its end, the item as source.
    pub cast_modifiers: Vec<Modifier>,
    /// f13: the effects its begin puts on its user, cast by it from the item (FACT
    /// `FUN_14061fd80`).
    pub effects: Vec<String>,
    /// f15: its end finishes it (FACT `FUN_14061f770`).
    pub ends_at_end: bool,
    /// f16: its cooldown in seconds, from its begin.
    pub cooldown: f32,
    /// f17: its blast skips the ray down and spawns at its user.
    pub skips_ray: bool,
    /// f18: its begin pays at any energy, the whole number less f8 set whatever its sign (FACT
    /// `FUN_14061f6c0`); without it a cost below 1 pays nothing.
    pub pays_always: bool,
}

impl BlastLeap {
    fn read(object: &Object<'_>) -> Self {
        Self {
            explosion: prefab_key(&text(object, 4)),
            delay: float(object, 6).unwrap_or(0.0),
            cost: whole(object, 8).unwrap_or(0),
            lift: float(object, 9).unwrap_or(0.0),
            cast_modifiers: mod_group(object, 12),
            effects: paths(object, 13),
            ends_at_end: boolean(object, 15, false),
            cooldown: float(object, 16).unwrap_or(0.0),
            skips_ray: boolean(object, 17, false),
            pays_always: boolean(object, 18, false),
        }
    }

    /// Whether it holds what the engine does not know: f15 beside an f6 above 0, which no install
    /// 0xC8 has.
    #[must_use]
    pub fn unknown(&self) -> bool {
        self.ends_at_end && self.delay > 0.0
    }
}

/// The melee 0x6C (s1), as far as trvd's swings leave it to the engine.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Melee {
    /// Field 5: the energy each swing start spends (FACT census exe 5), which the engine pays at
    /// the begin.
    pub cost: i64,
    /// Field 19's `ModDataGroup` f0: the swinger's modifiers from its begin to its end, with the
    /// item as source (OBSERVED: the Boomeranger's ×0.8).
    pub cast_modifiers: Vec<Modifier>,
    /// Field 23: its cooldown in seconds, from its begin.
    pub cooldown: f64,
    /// Field 31: a swing may spend into debt.
    pub debt: bool,
    /// Field 32: its cooldown's charges.
    pub charges: i64,
}

impl Melee {
    fn read(object: &Object<'_>) -> Self {
        Self {
            cost: whole(object, 5).unwrap_or(0),
            cast_modifiers: mod_group(object, 19),
            cooldown: double(object, 23).unwrap_or(0.0),
            debt: boolean(object, 31, false),
            charges: whole(object, 32).unwrap_or(1),
        }
    }
}

/// The fuel picker 0x1D0 (s1): it plays the last of its tiers whose threshold its holder's stored
/// pool of `kind` reaches (FACT `FUN_1406dce90`), and holds its own cooldown (FACT `FUN_1406dcce0`,
/// `FUN_1406dd860`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FuelPick {
    /// Field 0: the fuel type.
    pub kind: u32,
    /// Field 1: its tiers in list order, each {0 the threshold, 1 the item ([`prefab_key`])}.
    pub tiers: Vec<(f32, String)>,
    /// Field 2: its cooldown in seconds at its begin.
    pub cooldown: f64,
    /// Field 3: read by the server alone (FACT, the neon ninja's exe map), its meaning UNKNOWN, and
    /// not run: every OBSERVED use of one with it (20 of 20) plays as the picker without it.
    pub field_3: bool,
}

impl FuelPick {
    fn read(object: &Object<'_>) -> Self {
        let items = object.items(1).unwrap_or_default();
        let tiers = items
            .iter()
            .filter_map(|tier| tier.as_object().or_else(|| tier.as_sections()?.first()))
            .map(|tier| (float(tier, 0).unwrap_or(0.0), prefab_key(&text(tier, 1))));
        Self {
            kind: (whole(object, 0).and_then(|kind| u32::try_from(kind).ok())).unwrap_or(0),
            tiers: tiers.filter(|(_, item)| !item.is_empty()).collect(),
            cooldown: double(object, 2).unwrap_or(0.0),
            field_3: boolean(object, 3, false),
        }
    }

    /// The tier items a pool of `amount` reaches, in list order, the last its pick (FACT
    /// `FUN_1406dce90`).
    pub fn reached(&self, amount: f32) -> impl Iterator<Item = &str> {
        let reached = self.tiers.iter().filter(move |(at, _)| *at <= amount);
        reached.map(|(_, item)| item.as_str())
    }
}

/// The `ModDataGroup` at `field` of `object`: its f0.
fn mod_group(object: &Object<'_>, field: u64) -> Vec<Modifier> {
    object
        .get(field)
        .and_then(Value::as_object)
        .map(|group| Modifier::read_list(group, 0))
        .unwrap_or_default()
}

/// The fan 0x2FC: a shooter whose one `SetProjectileOrigin` spawns and draws for each of its
/// transforms in order, from one origin (FACT `FUN_140697cf0`; OBSERVED 21 of 21).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fan {
    /// s1, the fields of a 0xBA's (FACT `FUN_140697970`).
    pub shooter: Shooter,
    /// s2 f0: what each transform turns the shot's direction by, in degrees; an `identity`, 0 (FACT
    /// `FUN_140697950`, `FUN_140698210`).
    pub yaws: Vec<f32>,
    /// Whether a transform is of another class or has no degrees, which the engine does not run.
    pub unread: bool,
}

impl Fan {
    pub(super) fn read(s1: &Object<'_>, s2: &Object<'_>) -> Self {
        let (yaws, unread) = yaws(s2.items(0).unwrap_or_default());
        Self {
            shooter: Shooter::read(s1),
            yaws,
            unread,
        }
    }
}

/// What each of `transforms` turns a shot's direction by, in degrees, an `identity` 0, and whether
/// one is of another class or has no degrees ([`Fan`], [`Multishot`]).
fn yaws(transforms: &[Value<'_>]) -> (Vec<f32>, bool) {
    let transforms = transforms
        .iter()
        .filter_map(|item| item.as_sections()?.first());
    let yaw = |transform: &Object<'_>| match transform.str(0) {
        Some("identity") => Some(0.0),
        // Its class's name and its base, then its own field, numbered from 0 again.
        Some("yaw") => transform
            .fields
            .iter()
            .skip(2)
            .find_map(|field| (field.number == 0).then(|| field.value.as_f32()).flatten()),
        _ => None,
    };
    let yaws: Vec<Option<f32>> = transforms.map(yaw).collect();
    let unread = yaws.contains(&None);
    (yaws.into_iter().flatten().collect(), unread)
}

/// The multishot shooter 0x7E0: a 0xBA whose shot fires, from the rows of its s2 f0, the last
/// whose threshold its player's pool of fuel s1.f15 meets, one bullet and one draw per transform
/// in order, then spends that pool (FACT `FUN_14067e4f0`, `FUN_14067e720`; [`Multishot::row`],
/// [`Multishot::spend`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Multishot {
    /// s1, the fields of a 0xBA's (FACT `FUN_140698490`).
    pub shooter: Shooter,
    /// s2 f0, the `MultishotPattern` rows in file order.
    pub rows: Vec<MultishotRow>,
    /// Whether a row's transform is one the engine does not run, as a fan's ([`Fan::unread`]), or
    /// a row does not read as one.
    pub unread: bool,
}

/// One row of a [`Multishot`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MultishotRow {
    /// f0: what a shot of this row spends (FACT, +0x68).
    pub spend: f32,
    /// f1: the least pool that picks it (FACT, +0x98).
    pub threshold: f32,
    /// f2: its transforms as a fan's yaws ([`Fan::yaws`]; the same transform class, FACT).
    pub yaws: Vec<f32>,
}

impl Multishot {
    fn read(s1: &Object<'_>, s2: &Object<'_>) -> Self {
        let (mut rows, mut unread) = (Vec::new(), false);
        // A row that is no object, or whose f0 or f1 is no number, is unread too (absent is 0).
        for row in s2.items(0).unwrap_or_default() {
            let Some(row) = row.as_object() else {
                unread = true;
                continue;
            };
            let (yaws, odd) = yaws(row.items(2).unwrap_or_default());
            let number = |n| row.get(n).map_or(Some(0.0), Value::as_f32);
            let (spend, threshold) = (number(0), number(1));
            unread |= odd || spend.is_none() || threshold.is_none();
            rows.push(MultishotRow {
                spend: spend.unwrap_or(0.0),
                threshold: threshold.unwrap_or(0.0),
                yaws,
            });
        }
        Self {
            rows,
            shooter: Shooter::read(s1),
            unread,
        }
    }

    /// The row a shot fires at `pool`: the last whose threshold is at or below it; `None` fires
    /// nothing (FACT `FUN_14067e720`).
    #[must_use]
    pub fn row(&self, pool: f32) -> Option<&MultishotRow> {
        self.rows.iter().rfind(|row| row.threshold <= pool)
    }

    /// What a shot of `row` spends after its bullets, fuel f15 by the larger of the row's f0 and
    /// f16, whether a bullet left or not (FACT `FUN_14067e4f0`); `None` for f15 0 (FACT) and for a
    /// spend of 0, which changes nothing (ours: the two volleys at radiance 0 of golden `s1` told
    /// no `OnFuelChanged` of 15, OBSERVED).
    #[must_use]
    pub fn spend(&self, row: &MultishotRow) -> Option<(u32, f32)> {
        let spend = row.spend.max(self.shooter.fuel_amount);
        (self.shooter.fuel_type != 0 && spend != 0.0).then_some((self.shooter.fuel_type, spend))
    }
}

/// The summon 0x16E (s1; FACT, the note's section 4.2), each field at the schema's default when
/// left out. What it summons is the item's 0x146 ([`AbilityUse::spawner`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Summon {
    /// Field 0 (default 1): how many it summons.
    pub count: i64,
    /// Field 1: the farthest point from the caster, in blocks (FACT `FUN_14079e690`).
    pub range: f32,
    /// Field 3: without f17 or a target, the width over which its f0 points are spread at the
    /// caster + f1 × the direction (FACT `FUN_14079f270`, `+0x168`; the note's section 4.2).
    pub width: f32,
    /// Field 4: the energy it costs; begins only with energy above 0 (FACT `FUN_14079eb20`).
    pub cost: f32,
    /// Field 8: each summoned rig is armed with the caster's shown weapon at `AP_weapon` (FACT
    /// `FUN_14079f270`).
    pub weapon: bool,
    /// Field 10: its cooldown in seconds, started at the begin, raw: no named modifier (FACT
    /// `FUN_14079f120`, the note's section 3.5).
    pub cooldown: f64,
    /// Field 12's `ModDataGroup` f0: the caster's modifiers while it casts, with the item as
    /// source (FACT `FUN_14079f120`).
    pub cast_modifiers: Vec<Modifier>,
    /// Field 13: when it summons; 1 on release (FACT `FUN_14079ed30`), 0 at its animation's event
    /// 5 (FACT `FUN_14079eee0`).
    pub release: i64,
    /// Field 14: the animation state at its end (`idle`).
    pub end_state: String,
    /// Field 15: how far above the point it summons (FACT `FUN_14079e7c0`).
    pub height: f32,
    /// Field 16: the client's aim marker (FACT `FUN_14029b2f0`).
    pub aim_marker: String,
    /// Field 17: it summons at the client's target point (FACT `FUN_14079f270`).
    pub use_target: bool,
    /// Field 19 (default true): the summoned entity takes the caster's 0x2E f4 scale (FACT
    /// `FUN_14079f270`).
    pub scale: bool,
    /// Field 20 (default 1): its cooldown's charges.
    pub charges: i64,
}

impl Summon {
    fn read(object: &Object<'_>) -> Self {
        Self {
            count: whole(object, 0).unwrap_or(1),
            range: float(object, 1).unwrap_or(0.0),
            width: float(object, 3).unwrap_or(0.0),
            cost: float(object, 4).unwrap_or(0.0),
            weapon: boolean(object, 8, false),
            cooldown: double(object, 10).unwrap_or(0.0),
            cast_modifiers: mod_group(object, 12),
            release: whole(object, 13).unwrap_or(0),
            end_state: text(object, 14),
            height: float(object, 15).unwrap_or(0.0),
            aim_marker: text(object, 16),
            use_target: boolean(object, 17, false),
            scale: boolean(object, 19, true),
            charges: whole(object, 20).unwrap_or(1),
        }
    }
}

/// The self-cast 0x10E (s1; FACT, the note's sections 4.3 and 4.4), each field at the schema's
/// default when left out. Its targets are the item's finder ([`AbilityUse::finder`]); without
/// one, the caster.
#[derive(Debug, Clone, PartialEq)]
pub struct SelfCast {
    /// Field 0: the animation state it plays (`slam`, `shield`).
    pub state: String,
    /// Field 2: the effects each target gets, with the caster as source (FACT `FUN_1407428b0`).
    pub effects: Vec<String>,
    /// Field 3: its cooldown in seconds, started at the begin, through the named modifier
    /// `cooldown` (FACT `FUN_140742d50`, `FUN_140742330`; [`SelfCast::cooldown_with`]).
    pub cooldown: f64,
    /// Field 4: the effect the client plays when the cooldown ends.
    pub cooldown_vfx: String,
    /// Field 13: the sound the client plays when the cooldown ends.
    pub cooldown_sound: String,
    /// Field 7: the energy it costs, through the named modifier `useCost` (FACT `FUN_1407423e0`;
    /// [`SelfCast::cost_with`]); it begins only with energy of 0 or more when the cost is above 0
    /// (FACT `FUN_140742080`).
    pub cost: i64,
    /// Field 8: a bool (UNKNOWN; true for the ice mage's; no code of the 0x10E reads it).
    pub field_8: bool,
    /// Field 9: false, its effects apply at once, in its begin (FACT `FUN_140742d50` →
    /// `FUN_1407428b0`, the note's section 4.3); true, later (UNKNOWN; INFERRED: at its
    /// animation's event).
    pub deferred: bool,
    /// Field 10: its begin consumes one of its item through its holder's inventory (FACT
    /// `FUN_140742d50` → `FUN_140764360` → `FUN_1407453e0`): a flask's charge, where the item
    /// holds [`ItemCharges`] (`libretrv_world::flask`).
    pub consumes: bool,
    /// Field 11: false, the ability finishes at its animation's event 3 (FACT `FUN_1407426d0`,
    /// the note's section 4.3); true, only at its end, held on its holder's 0x81 till then (FACT
    /// `FUN_140742d50`, `FUN_140742470`).
    pub field_11: bool,
    /// Field 14: it needs a weapon (FACT `FUN_140742080`, interface `+0x550`).
    pub weapon_check: bool,
    /// Field 16: a bool (UNKNOWN).
    pub field_16: bool,
    /// Field 17: a toggle (FACT `FUN_140742080`, `FUN_140742d50`, `FUN_140742470`). A begin while its caster holds an effect whose source is the item
    /// is its off press: it passes once `toggle_wait` after the item's last paying begin, with no
    /// other test, pays and applies nothing, and its end removes those effects.
    pub toggle: bool,
    /// Field 18: the seconds after a paying begin before an off press passes.
    pub toggle_wait: f64,
    /// Field 19: a server-only double (UNKNOWN; set to now at the begin, the note's section 4.3).
    pub field_19: f64,
    /// Field 20 (default true): the effects' source rule. True, each takes its 0x0C from the
    /// caster and stores source −1, or the item on the caster itself; false, 0x0C f0 is the item
    /// and the source 0 (FACT `FUN_1407428b0` → `FUN_1406c22a0` or `FUN_1406c20d0`, the note's
    /// section 4.3).
    pub field_20: bool,
    /// Field 23 (default 1): its cooldown's charges.
    pub charges: i64,
}

impl SelfCast {
    pub(super) fn read(object: &Object<'_>) -> Self {
        Self {
            state: text(object, 0),
            effects: paths(object, 2),
            cooldown: double(object, 3).unwrap_or(0.0),
            cooldown_vfx: text(object, 4),
            cooldown_sound: text(object, 13),
            cost: whole(object, 7).unwrap_or(0),
            field_8: boolean(object, 8, false),
            deferred: boolean(object, 9, false),
            consumes: boolean(object, 10, false),
            field_11: boolean(object, 11, false),
            weapon_check: boolean(object, 14, false),
            field_16: boolean(object, 16, false),
            toggle: boolean(object, 17, false),
            toggle_wait: double(object, 18).unwrap_or(0.0),
            field_19: double(object, 19).unwrap_or(f64::MIN),
            field_20: boolean(object, 20, true),
            charges: whole(object, 23).unwrap_or(1),
        }
    }

    /// Whether a mob's use of it runs all of it: its effects at its begin
    /// (f9), its end at its state's `interruptible` (f11), one charge, no cost, which a mob has no
    /// energy for, and neither of CanBegin's checks (f14, the toggle f17).
    #[must_use]
    pub fn runs_on_mob(&self) -> bool {
        let checks = self.weapon_check || self.toggle;
        !self.deferred && !self.field_11 && self.charges <= 1 && self.cost <= 0 && !checks
    }

    /// Its cost f7 through `modifiers`' `useCost` ([`NamedModifier::apply`]).
    #[must_use]
    pub fn cost_with(&self, modifiers: &[NamedModifier]) -> f64 {
        // An int field (the schema): exact in a double.
        NamedModifier::apply(self.cost as f64, AbilityUse::USE_COST, modifiers)
    }

    /// Its cooldown f3 through `modifiers`' `cooldown` ([`NamedModifier::apply`]).
    #[must_use]
    pub fn cooldown_with(&self, modifiers: &[NamedModifier]) -> f64 {
        NamedModifier::apply(self.cooldown, AbilityUse::COOLDOWN, modifiers)
    }
}

/// The timed state 0x164, a brain's use (s1, s2; FACT `FUN_14063b0a0`, `FUN_14063b1b0`): its
/// begin plays s1 f4, the chain looping, until its length is up; then its end phase plays s1 f5
/// and starts s1 f8's cooldown, and the use ends, its brain free while the end state plays on.
/// Each field at the schema's default when left out.
#[derive(Debug, Clone, PartialEq)]
pub struct TimedUse {
    /// s1 f0: seconds from its begin to its release.
    pub length: f64,
    /// s1 f7 (default 0.35): its end phase comes no sooner than this after its begin.
    pub least: f64,
    /// s1 f4: the state its begin plays.
    pub begin: String,
    /// s1 f5: the state its end phase plays; empty for none.
    pub end: String,
    /// s1 f8: the cooldown its end phase starts, in seconds.
    pub cooldown: f64,
    /// s2 f1's f0: the modifiers it puts on its holder from its begin state's `hit_begin` to its
    /// end phase (FACT `FUN_14063b9f0`, [`super::CHANNEL`]).
    pub mods: Vec<Modifier>,
    /// The effect it puts on with them, its inline 0x108 at s2 f2 when that applies one (its s1
    /// the fields after it in s2, its s2 the next section; FACT, the registry), a prefab at
    /// `held` ([`Prefabs::get`]), which the state's `hit_end` takes off too.
    pub held: Option<Box<Prefab>>,
    /// Whether it holds what the engine does not run: energy it spends (s1 f11) or its effect and
    /// mods from its begin (s2 f6, in s4; none of the install's).
    pub unread: bool,
}

impl TimedUse {
    pub(super) fn read(sections: &[Object<'_>], held: &str) -> Self {
        let section = |at: usize| sections.get(at).cloned().unwrap_or_default();
        let (s1, s2) = (section(1), section(2));
        let (s1, s2) = (&s1, &s2);
        let fields = s2
            .fields
            .iter()
            .skip_while(|field| field.number != 2)
            .skip(1);
        let held = s2.get(2).and_then(Value::as_object).map(|base| {
            let pulse = [
                base.clone(),
                Object {
                    fields: fields.cloned().collect(),
                },
                section(3),
            ];
            super::effects::held_effect(super::PULSE_COMPONENT, pulse.into(), held)
        });
        let pulse = held
            .as_ref()
            .and_then(|held| match &held.effect.as_ref()?.detail {
                EffectDetail::Pulse(pulse) => Some(!pulse.applies.effect.is_empty()),
                _ => None,
            });
        let mods = s2.get(1).and_then(Value::as_object);
        Self {
            length: double(s1, 0).unwrap_or(0.0),
            least: double(s1, 7).unwrap_or(0.35),
            begin: text(s1, 4),
            end: text(s1, 5),
            cooldown: double(s1, 8).unwrap_or(0.0),
            mods: mods.map_or_else(Vec::new, |mods| Modifier::read_list(mods, 0)),
            unread: whole(s1, 11).unwrap_or(0) != 0 || boolean(&section(4), 6, false),
            held: held.filter(|_| pulse == Some(true)),
        }
    }

    /// Whether it puts an effect or mods on its holder.
    #[must_use]
    pub fn holds(&self) -> bool {
        self.held.is_some() || !self.mods.is_empty()
    }

    /// Seconds from its begin to its end phase: its length, at least s1 f7.
    #[must_use]
    pub fn lasts(&self) -> f64 {
        self.length.max(self.least)
    }

    /// The states it plays, its begin's and its end's.
    pub fn states(&self) -> impl Iterator<Item = &str> {
        [self.begin.as_str(), self.end.as_str()]
            .into_iter()
            .filter(|state| !state.is_empty())
    }
}

/// The event of a channel's state that starts it with its f24 set, and the one that releases it
/// (FACT `FUN_1406d8e90`: events 11 and 12).
pub const CHANNEL_EVENTS: [&str; 2] = ["start_fire", "stop_fire"];

/// A creature's channel releases this long after its start at the latest (FACT `FUN_1406d8b60`).
pub const CHANNEL_LONGEST: f32 = 3.5;

/// The channel 0x184, a brain's use or a player's held one (s1; FACT `FUN_1406d8fe0`,
/// `FUN_1406d9120`, `FUN_1406d84c0`, `FUN_1406d8490`, `FUN_1406d8b60`): its begin plays f0 and puts f14's mods on its user; it starts
/// ([`ChannelUse::start`]) and ticks then and each f7 after, each tick its f15 shape at its f3
/// bone posed, turned by the bone, hitting up to f25 of what it finds with its f6 (the item's hit)
/// where hostile and healing by f22 where its user owns it; it
/// releases ([`ChannelUse::release`]), and its end takes the mods off. Each field at the schema's
/// default when left out; f1, f2 and f18 to f21 are its client's.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelUse {
    /// f0: the state its begin plays.
    pub state: String,
    /// f15 on the bone f3; `None` for a shape of no kind.
    pub volume: Option<MeleeVolume>,
    /// f7: seconds between its ticks.
    pub period: f32,
    /// f14's f0: its user's modifiers from its begin to its end.
    pub mods: Vec<Modifier>,
    /// f17: its cooldown in seconds, from its begin.
    pub cooldown: f64,
    /// f24: it starts at its state's start event, else at its begin.
    pub at_event: bool,
    /// f25 (default 100): the most a tick finds.
    pub most: usize,
    /// f22: its heal of its user's own minions in its shape, heal type 5 (FACT `FUN_1406d84c0`).
    pub heal: super::HealingParameters,
    /// Whether it holds what the engine does not run: health spent a tick (f23, FACT
    /// `FUN_1406d83d0`), or effects its heal puts on (ours: no install channel's does).
    pub unread: bool,
}

impl ChannelUse {
    pub(super) fn read(object: &Object<'_>) -> Self {
        let heal = (object.get(22).and_then(Value::as_object))
            .map(super::HealingParameters::read)
            .unwrap_or_default();
        let shape = object.get(15).and_then(Value::as_object);
        let bone = Some(text(object, 3)).filter(|bone| !bone.is_empty());
        Self {
            state: text(object, 0),
            volume: (shape.and_then(super::melee::shape)).map(|shape| MeleeVolume { shape, bone }),
            period: float(object, 7).unwrap_or(0.0),
            mods: mod_group(object, 14),
            cooldown: double(object, 17).unwrap_or(0.0),
            at_event: boolean(object, 24, false),
            most: whole(object, 25).map_or(100, |most| usize::try_from(most).unwrap_or(0)),
            unread: float(object, 23).unwrap_or(0.0) != 0.0
                || !heal.on_target.is_empty()
                || !heal.on_healer.is_empty(),
            heal,
        }
    }

    /// Whether the engine runs it whole, a mob's or a player's: it holds nothing unread, a shape,
    /// and ticks apart (ours).
    #[must_use]
    pub fn runs_whole(&self) -> bool {
        !self.unread && self.volume.is_some() && self.period > 0.0
    }

    /// Seconds from its begin to its start in `path`, its state's: the start event with f24 set,
    /// else at once; `None` where that event never comes.
    #[must_use]
    pub fn start(&self, path: &SwingPath) -> Option<f32> {
        if self.at_event {
            path.event(CHANNEL_EVENTS[0])
        } else {
            Some(0.0)
        }
    }

    /// Seconds from its begin to its release in `path`: its release event, [`CHANNEL_LONGEST`]
    /// after its start, or its state's end (for the exe's Ability layer back in an idle state),
    /// the first of them.
    #[must_use]
    pub fn release(&self, path: &SwingPath) -> f32 {
        let longest = self.start(path).map(|start| start + CHANNEL_LONGEST);
        let ends = path.event(CHANNEL_EVENTS[1]).into_iter().chain(longest);
        ends.fold(path.duration, f32::min)
    }
}

/// The movement type (s1 f16) of a dash 0x78 that leaps (FACT, the exe's `MovementType_Leap`).
pub const LEAP_MOVEMENT: i64 = 2;

/// The dash 0x78 as a mob's leap, a brain's use (s1; FACT `FUN_14075cd50`, `FUN_14075a930`,
/// `FUN_14075d820`, `FUN_14075bfc0`): its begin plays f13 and slows its
/// user by f4 until its jump at the state's `leap` event; it flies playing f14 and lands playing
/// f15, whose `hit` hits about it with f1. A player's jumps at its release instead, paying f5, at
/// f28 × its velocity + f20 at its client's target + f21 up, and its landing wears the blocks of
/// that sphere too (FACT `FUN_14075c400`, `FUN_14075bfc0`). Each field
/// at the schema's default when left out; f0, f12 (a charge's path hit) and f29 are
/// neither's.
#[derive(Debug, Clone, PartialEq)]
pub struct LeapUse {
    /// f13, f14 and f15: the states of its begin, its flight and its landing.
    pub states: [String; 3],
    /// f1: the hit at its landing.
    pub hit: DamageParameters,
    /// f3 (default 1): that hit's radius about its user's box centre.
    pub radius: f32,
    /// f4 (default 1): its user's MovementSpeed factor from its begin to its jump.
    pub slow: f32,
    /// f20: the speed of its lob at its target.
    pub speed: f32,
    /// f21: the speed it rises at without one.
    pub rise: f32,
    /// f5: a player's energy, paid at its jump by the 0xBA rule (FACT `FUN_14075b6f0`).
    pub cost: i64,
    /// f28 (default 1): how much of a player's velocity its jump keeps (FACT `FUN_14075a930`).
    pub carry: f32,
    /// f23: how many seconds of its flight ahead a falling user's landing looks.
    pub sweep: f32,
    /// f24: its cooldown in seconds, from its begin.
    pub cooldown: f64,
    /// Whether it holds what a mob's leap does not run: another movement type than
    /// [`LEAP_MOVEMENT`] (f16; a charge, a teleport), energy (f5) or a hit that wears blocks.
    pub unread: bool,
}

impl LeapUse {
    pub(super) fn read(object: &Object<'_>) -> Self {
        let empty = Object::default();
        let hit =
            DamageParameters::read(object.get(1).and_then(Value::as_object).unwrap_or(&empty));
        let unread = whole(object, 16).unwrap_or(0) != LEAP_MOVEMENT
            || whole(object, 5).unwrap_or(0) != 0
            || hit.hit.block_damage > 0;
        Self {
            states: [13, 14, 15].map(|field| text(object, field)),
            hit,
            radius: float(object, 3).unwrap_or(1.0),
            slow: float(object, 4).unwrap_or(1.0),
            speed: float(object, 20).unwrap_or(0.0),
            rise: float(object, 21).unwrap_or(0.0),
            cost: whole(object, 5).unwrap_or(0),
            carry: float(object, 28).unwrap_or(1.0),
            sweep: float(object, 23).unwrap_or(0.0),
            cooldown: double(object, 24).unwrap_or(0.0),
            unread,
        }
    }
}

/// The movement type (s1 f16) of a dash 0x78 that teleports (FACT, the exe's
/// `MovementType_Teleport`; the neon ninja's Stasis Blade, the install's only one).
pub const TELEPORT_MOVEMENT: i64 = 1;

/// The dash 0x78 as a player's teleport (s1; FACT `FUN_14075b4d0`, `FUN_14075cd50`,
/// `FUN_14075cb10`, `FUN_14075a930`, `FUN_14075cf80`): its begin slows
/// its user by f4 until its end; its client picks the point, which the authority clamps; its end
/// pays f5 and hits each hostile body on its way once with f1. Each field at the schema's default
/// when left out; f0 (the client's distance), f3 and f12 are not a teleport's.
#[derive(Debug, Clone, PartialEq)]
pub struct Dash {
    /// f1: the hit on each hostile body on its way.
    pub hit: DamageParameters,
    /// f4 (default 1): its user's MovementSpeed factor from its begin to its end.
    pub slow: f32,
    /// f5: the energy its end pays, by the 0xBA rule (FACT `FUN_14075b6f0`).
    pub cost: i64,
    /// f24: its cooldown in seconds, from its begin.
    pub cooldown: f64,
}

impl Dash {
    fn read(object: &Object<'_>) -> Self {
        let empty = Object::default();
        let hit = object.get(1).and_then(Value::as_object).unwrap_or(&empty);
        Self {
            hit: DamageParameters::read(hit),
            slow: float(object, 4).unwrap_or(1.0),
            cost: whole(object, 5).unwrap_or(0),
            cooldown: double(object, 24).unwrap_or(0.0),
        }
    }
}

/// The blink 0xE6 (s1; FACT `FUN_1407a4ca0`, `FUN_1407a4990`, `FUN_1407a40d0`): its begin does nothing on the authority; its client sends its direction
/// in `SetDirection` and moves itself, and the authority then pays f1 by the above-zero rule, or
/// does nothing at all, spawns its 0x146 where its player stood, moves its player f0 along the
/// direction to the first block, and starts f6. Each field at the schema's default when left out.
#[derive(Debug, Clone, PartialEq)]
pub struct Blink {
    /// f0: how far it moves its player, in blocks.
    pub distance: f32,
    /// f1: its energy, paid whole while the whole number is above 0.
    pub cost: i64,
    /// f6: its cooldown in seconds, from its move.
    pub cooldown: f64,
    /// f7 and f8: its cooldown's VFX and sound.
    pub cooldown_vfx: String,
    /// See [`Blink::cooldown_vfx`].
    pub cooldown_sound: String,
    /// f13 (default 0): whether its direction is its client's 3-D aim (1), rather than its
    /// player's facing made flat (0).
    pub aim_3d: bool,
    /// Whether it holds what the engine does not run: f9 (a blink to a found entity), f10 (its
    /// 0x146 after the move), f11 (the found entity destroyed) or f12 (an animation to wait for).
    pub unread: bool,
}

impl Blink {
    fn read(object: &Object<'_>) -> Self {
        let set = |field| boolean(object, field, false);
        Self {
            distance: float(object, 0).unwrap_or(0.0),
            cost: whole(object, 1).unwrap_or(0),
            cooldown: double(object, 6).unwrap_or(0.0),
            cooldown_vfx: text(object, 7),
            cooldown_sound: text(object, 8),
            aim_3d: whole(object, 13) == Some(1),
            unread: set(9) || set(10) || set(11) || !text(object, 12).is_empty(),
        }
    }
}

/// The animated use 0x14E (s1; FACT `FUN_140672ef0`, `FUN_140672b70`, `FUN_140672cb0`): its begin plays state f0 on its player's client, whose root motion
/// moves it, pays f3 and starts f5; it may not begin with f3 above 0 and its energy below 0, nor
/// while its player or an effect it holds is tagged [`Animated::NO_DODGE`]. Its client's
/// animation event 3 ends it. Each field at the schema's default when left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Animated {
    /// f0: the state its player's animation set plays.
    pub state: String,
    /// f3: its energy, paid while the whole number is not below 0.
    pub cost: i64,
    /// f5: its cooldown in seconds, from its begin.
    pub cooldown: f64,
    /// f6 and f7: its cooldown's VFX and sound.
    pub cooldown_vfx: String,
    /// See [`Animated::cooldown_vfx`].
    pub cooldown_sound: String,
    /// Whether it holds what the engine does not run: f4's mods while it plays.
    pub unread: bool,
}

impl Animated {
    /// The tag that refuses its begin on its player or an effect it holds (FACT `FUN_1407a2390`).
    pub const NO_DODGE: &'static str = "no dodge";

    fn read(object: &Object<'_>) -> Self {
        Self {
            state: text(object, 0),
            cost: whole(object, 3).unwrap_or(0),
            cooldown: double(object, 5).unwrap_or(0.0),
            cooldown_vfx: text(object, 6),
            cooldown_sound: text(object, 7),
            unread: !mod_group(object, 4).is_empty(),
        }
    }
}

/// The grapple 0x27C (s1; FACT map-exe section 1): its begin does
/// nothing; its release, its client's end, starts f9 and fires its one hook at the origin its
/// client sent, or at the first within `GRAPPLE_WAIT` of the release (FACT `FUN_1406e2200`,
/// `FUN_1406e40d0`), drawing once; the 0x27E of what the hook spawns where it meets something holds
/// it there ([`super::GRAPPLE_ATTACH_COMPONENT`]), and one not held within f15 of its fire ends,
/// its cooldown cut to f35 with f34 (FACT `FUN_1406e32e0`). A held one pulls its user at f17 and
/// pays f2 at its end (FACT `FUN_1406e40d0`, `FUN_1406e25c0`). Each field at the
/// schema's default when left out, but f7 left out is read as 0 (ours; both Lancer files write 1).
#[derive(Debug, Clone, PartialEq)]
pub struct Grapple {
    /// f0: its hook's speed.
    pub speed: f32,
    /// f1: its hook's life in seconds, its range f0 × f1 (FACT `FUN_1406e2980`).
    pub life: f32,
    /// f2: its energy at its end once held, a negative one a gain; above 0 only, one of 1 or more
    /// holds its begin (FACT `FUN_1406e2340`).
    pub cost: i64,
    /// f9: its cooldown in seconds, from its release.
    pub cooldown: f64,
    /// f15: how long its hook may go unheld from its fire, in seconds.
    pub unheld: f32,
    /// f17: the speed it pulls its user at once held, in blocks a second.
    pub pull_speed: f32,
    /// f30's one hook.
    pub hook: String,
    /// f33: whether f2 is paid at any energy, else above 0 only (FACT `FUN_1406e25c0`).
    pub pays_always: bool,
    /// f34 and f35: the cooldown a miss is cut to, `None` without f34.
    pub miss_cut: Option<f64>,
    /// Whether it holds what the engine does not run: f13 and f14 (a found entity), f28 (stop
    /// dead), f29 (an animation event to fire at), f32 (an unheld cost, ours), more than one hook,
    /// or f7 0, which no begin cuts short (FACT `FUN_1406e2310`; whether the begin is refused is
    /// unread).
    pub unread: bool,
}

impl Grapple {
    fn read(object: &Object<'_>) -> Self {
        let set = |field| whole(object, field).is_some_and(|value| value != 0);
        let hooks = paths(object, 30);
        let cut = whole(object, 35).map_or(0.0, |cut| cut as f64);
        Self {
            speed: float(object, 0).unwrap_or(0.0),
            life: float(object, 1).unwrap_or(0.0),
            cost: whole(object, 2).unwrap_or(0),
            cooldown: double(object, 9).unwrap_or(0.0),
            unheld: float(object, 15).unwrap_or(0.0),
            pull_speed: float(object, 17).unwrap_or(0.0),
            hook: hooks.first().cloned().unwrap_or_default(),
            pays_always: set(33),
            miss_cut: set(34).then_some(cut),
            unread: !set(7)
                || set(13)
                || set(14)
                || set(28)
                || set(32)
                || whole(object, 29).unwrap_or(-1) >= 0
                || hooks.len() > 1,
        }
    }
}

/// The movement type (s1 f16) of a dash 0x78 that charges, its default (FACT, the exe's
/// `MovementType_Charge`; the knight's Charge!, the 103-457 install's only one a player uses).
pub const CHARGE_MOVEMENT: i64 = 0;

/// The dash 0x78 as a player's charge (s1; FACT `FUN_14075b4d0`, `FUN_14075cd50`,
/// `FUN_14075a930`, `FUN_14075d820`, `FUN_14075bd30`, `FUN_14075bfc0`): its
/// begin slows its user by f4 until its end, whose jump pays f5; in flight its path hit hits each
/// hostile about its user once, and its stop the end hit. Each field at the schema's default when
/// left out; f0 (the client's distance) is not the authority's.
#[derive(Debug, Clone, PartialEq)]
pub struct Rush {
    /// f1: the hit about its user where it stops (`+0xE0`).
    pub end: DamageParameters,
    /// f12: the hit on each hostile about its user in flight, once a use (`+0x630`).
    pub path: DamageParameters,
    /// f3 (default 1): both hits' radius about its user's box centre; it stops once its squared
    /// distance to its aim is below half of it, d² < f3 × 0.5.
    pub radius: f32,
    /// f4 (default 1): its user's MovementSpeed factor from its begin to its end.
    pub slow: f32,
    /// f5: the energy its jump pays, by the 0xBA rule (FACT `FUN_14075b6f0`).
    pub cost: i64,
    /// f24: its cooldown in seconds, from its begin.
    pub cooldown: f64,
}

impl Rush {
    fn read(object: &Object<'_>) -> Self {
        let empty = Object::default();
        let hit = |field| {
            DamageParameters::read(
                object
                    .get(field)
                    .and_then(Value::as_object)
                    .unwrap_or(&empty),
            )
        };
        Self {
            end: hit(1),
            path: hit(12),
            radius: float(object, 3).unwrap_or(1.0),
            slow: float(object, 4).unwrap_or(1.0),
            cost: whole(object, 5).unwrap_or(0),
            cooldown: double(object, 24).unwrap_or(0.0),
        }
    }
}

/// The item effects 0x12A of a passive (s0; FACT `FUN_1406cf9b0`, `FUN_1406cfa10`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemEffects {
    /// Field 0: the effects its wearer holds while it is equipped.
    pub effects: Vec<String>,
    /// Field 1 (default false, the schema): whether the wearer casts them; without it they have no
    /// caster and no source (FACT `FUN_1406cf620`).
    pub casts: bool,
}

impl ItemEffects {
    fn read(object: &Object<'_>) -> Self {
        Self {
            effects: paths(object, 0),
            casts: boolean(object, 1, false),
        }
    }
}

/// The item charges 0x174 (s0; FACT `FUN_140732d30`, `FUN_140732960`, `FUN_140732ac0`), each
/// field at the schema's default when left out: the count of an item fed by its holder's fuel
/// pool, `clamp(pool, 0, capacity)`, shown on its bar slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemCharges {
    /// Field 1 (default 1): its capacity where `capacity_stat` names none.
    pub capacity: i64,
    /// Field 2 (default −1, none): the holder's stat that gives its capacity, floored (a flask's
    /// 16, MaxFlasks).
    pub capacity_stat: i64,
    /// Field 3 (default true): the item goes when its last charge does (FACT `FUN_1407453e0`); the
    /// engine removes none, so an item with it is not run ([`Readiness::unread`]; false on every
    /// flask).
    pub removed_at_empty: bool,
    /// Field 4: its model while it holds a charge.
    pub full: String,
    /// Field 5: its model at none.
    pub empty: String,
    /// Field 6 (default 0): the fuel type of the pool (a flask's 3, `flask`).
    pub fuel: i64,
}

impl ItemCharges {
    fn read(object: &Object<'_>) -> Self {
        Self {
            capacity: whole(object, 1).unwrap_or(1),
            capacity_stat: whole(object, 2).unwrap_or(-1),
            removed_at_empty: boolean(object, 3, true),
            full: text(object, 4),
            empty: text(object, 5),
            fuel: whole(object, 6).unwrap_or(0),
        }
    }
}

/// The thrower 0x72 (s1; FACT, its fields `FUN_1407aad80`, the throw `FUN_1407a9b70`), each field
/// at the schema's default when left out.
#[derive(Debug, Clone, PartialEq)]
pub struct Thrower {
    /// Field 0: the projectile it throws.
    pub bullet: String,
    /// Field 1 (default 1): the throw's speed, times its direction.
    pub speed: f32,
    /// Field 2 (default −15): the gravity set on the projectile (`FUN_1408fbaa0`).
    pub gravity: f32,
    /// Field 9: a throw takes one from the item's stack, or stops (`FUN_140764360`).
    pub consumes: bool,
    /// Field 10 (default 1): the thrower's MovementSpeed factor from its begin to its throw
    /// (`FUN_1407aab30`, `FUN_1407a9b70`).
    pub slow: f32,
    /// Field 11: its energy cost through the modifier `useCost`, checked at the begin and spent
    /// at the throw (`FUN_1407a98b0`, `FUN_1407a9a20`).
    pub cost: f32,
    /// Field 12 (default true): the thrower's client spawns the projectile ahead of the server,
    /// with one draw of its shot generator (`FUN_1402773a0`).
    pub predicted: bool,
    /// Field 16: its cooldown in seconds, through the modifier `cooldown`, started at the throw
    /// (`FUN_14065ca10`, `FUN_1407a9b70`).
    pub cooldown: f64,
    /// Field 20: the fuel of field 19's type it needs and spends at the throw (`FUN_1407a98b0`);
    /// not run yet.
    pub fuel: f32,
    /// Field 22: a brain's throw sets its projectile's life (0xAE f2) to the time its aim meets
    /// its target in (FACT `FUN_1407a9b70` calls `FUN_140786320` with `FUN_1407aa350`'s time:
    /// its lob's, else its distance over f1, else 10 s with no target); a player's aim sets no
    /// time, so its throw stays off the engine ([`Thrower::runs_all`]).
    pub field_22: bool,
    /// Fields 24 and 25: `CollisionFlags` f0, to the projectile's 0xAE f6 ([`Thrower::mask`]) and
    /// f11, its bounce (`FUN_1407844d0`; OBSERVED install: the rubber bomb's), which a 0xAE does
    /// not run yet.
    pub masks: [Vec<i64>; 2],
    /// Field 26 (default 1): the charges of its f16 cooldown.
    pub charges: i64,
    /// A charged throw 0x2F8's tiers, its s2 (its s1 is this; FACT `FUN_14063be40` calls the
    /// 0x72's ctor); `None` for a 0x72.
    pub charge: Option<ThrowCharge>,
}

impl Thrower {
    pub(super) fn read(object: &Object<'_>) -> Self {
        let flags = |number| {
            object
                .get(number)
                .and_then(Value::as_object)
                .map(|flags| wholes(flags, 0))
                .unwrap_or_default()
        };
        Self {
            bullet: prefab_key(&text(object, 0)),
            speed: float(object, 1).unwrap_or(1.0),
            gravity: float(object, 2).unwrap_or(-15.0),
            consumes: boolean(object, 9, false),
            slow: float(object, 10).unwrap_or(1.0),
            cost: float(object, 11).unwrap_or(0.0),
            predicted: boolean(object, 12, true),
            cooldown: double(object, 16).unwrap_or(0.0),
            fuel: float(object, 20).unwrap_or(0.0),
            field_22: boolean(object, 22, false),
            masks: [flags(24), flags(25)],
            charges: whole(object, 26).unwrap_or(1),
            charge: None,
        }
    }

    /// Whether the engine runs all of it: its client predicts the throw, without f22, fuel or a
    /// mask in f25 ([`Readiness::unread`]).
    #[must_use]
    pub fn runs_all(&self) -> bool {
        self.predicted && !self.field_22 && self.fuel <= 0.0 && self.masks[1].is_empty()
    }

    /// The collision mask f24 gives its projectile over its prefab's: its flags together (OBSERVED
    /// `[1]` is f6 1 on the wire, 27 of 27); `None` without any.
    #[must_use]
    pub fn mask(&self) -> Option<i64> {
        let [flags, _] = &self.masks;
        (!flags.is_empty()).then(|| flags.iter().fold(0, |mask, flag| mask | flag))
    }

    /// Its cost f11 through `modifiers`' `useCost` ([`NamedModifier::apply`]).
    #[must_use]
    pub fn cost_with(&self, modifiers: &[NamedModifier]) -> f64 {
        NamedModifier::apply(f64::from(self.cost), AbilityUse::USE_COST, modifiers)
    }

    /// Its cooldown f16 through `modifiers`' `cooldown` ([`NamedModifier::apply`]).
    #[must_use]
    pub fn cooldown_with(&self, modifiers: &[NamedModifier]) -> f64 {
        NamedModifier::apply(self.cooldown, AbilityUse::COOLDOWN, modifiers)
    }
}

/// The spawn pattern use (index 291; FACT `FUN_140796990` its begin, `FUN_1407966b0` its key
/// events, `FUN_1407967e0` its spawns, the visitor `0x140796b40` its fields).
pub const PATTERN_USE: u64 = 0x246;

/// A spawn pattern 0x246 (s1), a brain's use (FACT, [`PATTERN_USE`]'s functions): its begin starts
/// its cooldown and plays its state, and once, at the state's `hit_begin`, or at its
/// `interruptible` where none came first, it spawns each of its prefabs where its shape puts it
/// (at its begin where it names no state). The bee's `nova_stinger` holds one, five stingers in a
/// ring.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnPattern {
    /// Field 0: the state its begin plays (`instant_spin`).
    pub state: String,
    /// Field 3: the prefabs it spawns, each once, in the shape's turn.
    pub spawns: Vec<String>,
    /// Field 4: its cooldown in seconds, started at the begin (FACT `FUN_14065ca10`'s duration).
    pub cooldown: f64,
    /// Field 8: where each goes and how fast.
    pub shape: PatternShape,
}

/// A spawn pattern's shape, 0x246 s1 f8's class (FACT, the registry `FUN_14086b8d0`).
#[derive(Debug, Clone, PartialEq)]
pub enum PatternShape {
    /// `ring` (FACT `FUN_14086c630`): spawn `i` of `n` at the angle `i × 2π / n` on from its user's
    /// yaw, `radius` (f0, default 1) out along it on the ground plane from its user's feet, then
    /// `offset` (f2) on, its velocity f1 turned by that angle about the vertical, facing it.
    Ring {
        /// Field 0.
        radius: f32,
        /// Field 1.
        velocity: [f32; 3],
        /// Field 2.
        offset: [f32; 3],
    },
    /// `basic` (FACT `FUN_14086bfc0`): each at its user's feet plus `offset` (f1, unturned), its
    /// velocity f0 turned as its user faces, facing its user's yaw.
    Basic {
        /// Field 0.
        velocity: [f32; 3],
        /// Field 1.
        offset: [f32; 3],
    },
    /// `arc` (FACT `FUN_14086bbc0`, the generator a 0x11A's `Arc` place shares): fanned before its
    /// user as [`super::ArcPlace`] says.
    Arc(super::ArcPlace),
    /// Another class (`npcattacktarget`, `randominradius`, `randomvelocity`, `target`,
    /// `throwtarget` among them), unread.
    Other(String),
}

impl SpawnPattern {
    pub(super) fn read(object: &Object<'_>) -> Self {
        let shape = object.get(8).and_then(Value::as_object);
        let class = shape.map(|shape| text(shape, 0)).unwrap_or_default();
        let fields = shape
            .and_then(|shape| shape.get(1)?.as_object().cloned())
            .unwrap_or_default();
        let vector = |number| super::effects::floats(&fields, number, [0.0; 3]);
        let shape = if class.eq_ignore_ascii_case("ring") {
            PatternShape::Ring {
                radius: float(&fields, 0).unwrap_or(1.0),
                velocity: vector(1),
                offset: vector(2),
            }
        } else if class.eq_ignore_ascii_case("basic") {
            PatternShape::Basic {
                velocity: vector(0),
                offset: vector(1),
            }
        } else if class.eq_ignore_ascii_case(super::effects::ARC) {
            PatternShape::Arc(super::ArcPlace::read(&fields))
        } else {
            PatternShape::Other(class)
        };
        Self {
            state: text(object, 0),
            spawns: paths(object, 3),
            cooldown: double(object, 4).unwrap_or(0.0),
            shape,
        }
    }

    /// Whether a mob's use runs all of it: a shape the engine places and something to spawn.
    #[must_use]
    pub fn runs_on_mob(&self) -> bool {
        !self.spawns.is_empty() && !matches!(self.shape, PatternShape::Other(_))
    }

    /// Where its spawn `index` goes from a user standing at `feet` facing `yaw` (0 facing +z,
    /// growing towards +x): its place, its velocity and the yaw it faces; `None` for a shape the
    /// engine does not place.
    #[must_use]
    pub fn place(
        &self,
        index: usize,
        feet: [f32; 3],
        yaw: f32,
    ) -> Option<([f32; 3], [f32; 3], f32)> {
        let turned = |[x, y, z]: [f32; 3], angle: f32| {
            let (sin, cos) = angle.sin_cos();
            [x * cos + z * sin, y, z * cos - x * sin]
        };
        let count = self.spawns.len().max(1) as f32;
        match &self.shape {
            PatternShape::Ring {
                radius,
                velocity,
                offset,
            } => {
                let angle = index as f32 * std::f32::consts::TAU / count + yaw;
                let out = [angle.sin() * radius, 0.0, angle.cos() * radius];
                let at = std::array::from_fn(|k| feet[k] + out[k] + offset[k]);
                Some((at, turned(*velocity, angle), angle))
            }
            PatternShape::Basic { velocity, offset } => {
                let at = std::array::from_fn(|k| feet[k] + offset[k]);
                Some((at, turned(*velocity, yaw), yaw))
            }
            PatternShape::Arc(arc) => {
                let step = arc.span / (count - 1.0).max(1.0);
                let angle = yaw + (arc.start + step * index as f32).to_radians();
                let out = [angle.sin() * arc.radius, 0.0, angle.cos() * arc.radius];
                let at = std::array::from_fn(|k| feet[k] + out[k] + arc.offset[k]);
                Some((at, turned(arc.launch, angle), angle))
            }
            PatternShape::Other(_) => None,
        }
    }
}

/// A brain's 0x72 (s1): its thrower and what a mob's throw reads beside it (FACT `FUN_1407aab30`,
/// `FUN_1407a9b70`, `FUN_1407aa6b0`). Fields 4 to 8, 13 and 14 are what its use plays beside: f4
/// the state its throw plays, the others its client's sounds and effects, which the server's 0x6A
/// leaves alone (FACT: `FUN_1407aa210` and `FUN_1407aa770` hand
/// them to its slots 25 to 30, each a bare return in the shared vtable `0x1411369a8`, played in
/// the client's `0x141078180`).
#[derive(Debug, Clone, PartialEq)]
pub struct BrainThrow {
    /// Its thrower.
    pub thrower: Thrower,
    /// Field 3: the state its begin plays.
    pub state: String,
    /// Fields 17 and 18 (UNKNOWN): whether either is set, empty in every roster throw.
    pub unknown: bool,
    /// Field 21 (default 1): the target's velocity times this leads a mob's aim.
    pub lead: f32,
    /// Field 23: the arc rule of a mob's aim, as a `ThrowTarget`'s ([`super::ThrowTarget`]).
    pub arc: i64,
}

impl BrainThrow {
    pub(super) fn read(object: &Object<'_>) -> Self {
        Self {
            thrower: Thrower::read(object),
            state: text(object, 3),
            unknown: [17, 18]
                .into_iter()
                .any(|number| !text(object, number).is_empty()),
            lead: float(object, 21).unwrap_or(1.0),
            arc: whole(object, 23).unwrap_or(0),
        }
    }

    /// Whether a mob's use runs all of it: no stack, cost or fuel, which a mob holds none of, and
    /// no bounce, charges or unknown field, which the engine does not run on one (ours). Its slow
    /// (f10) and its f22 run (`Sim::mob_throw`, `Sim::brain_throw`); what it plays beside is its
    /// client's.
    #[must_use]
    pub fn runs_on_mob(&self) -> bool {
        let throw = &self.thrower;
        let spends = throw.consumes || throw.cost > 0.0 || throw.fuel > 0.0;
        let unrun = !throw.masks[1].is_empty() || self.unknown || throw.charges != 1;
        !spends && !unrun && (0..=2).contains(&self.arc)
    }

    /// Whether a turret's use runs all of it: as a mob's ([`BrainThrow::runs_on_mob`]), its client
    /// predicting it as a player's ([`Thrower::predicted`]); its slow moves nothing (FACT: a turret
    /// stands).
    #[must_use]
    pub fn runs_on_turret(&self) -> bool {
        self.thrower.predicted && self.runs_on_mob()
    }
}

/// The launcher 0x222 (s1; FACT, its fields `FUN_14065afd0`, the shot `FUN_140659d10`), each field
/// at the schema's default when left out. Fields 5, 7 and 14 are the client's sound, effect and
/// animation; 10, 12, 15 and 17 are on none of the paths read (UNKNOWN).
#[derive(Debug, Clone, PartialEq)]
pub struct Launcher {
    /// Field 1: the projectile it fires.
    pub bullet: String,
    /// Field 2: the energy a shot spends when above 0 (`FUN_140659c30`); not run yet.
    pub cost: f32,
    /// Field 3 (default 50): the shot's speed, times its direction.
    pub speed: f32,
    /// Field 4 (default −15): the gravity set on the projectile.
    pub gravity: f32,
    /// Field 6: its cooldown in seconds, started at each shot (`FUN_14065ca10`).
    pub cooldown: f32,
    /// Field 8: the bone it fires from, which the authority uses for an origin over 8 blocks away.
    pub bone: String,
    /// Field 11 (default 0.5): the aim's lift, `normalize(aim + f11 · up)` (`FUN_14065a440`).
    pub lift: f32,
    /// Field 13: it fires again each f6 while held (`FUN_14065af60`).
    pub repeat: bool,
    /// Field 16 (default −1): when above 0, the projectile's life, its 0xAE f2 (`FUN_140786320`).
    pub life: Option<f32>,
    /// Field 18: `CollisionFlags` f0, to the projectile's 0xAE f11 (how: UNKNOWN); not run yet.
    pub mask: Vec<i64>,
}

impl Launcher {
    fn read(object: &Object<'_>) -> Self {
        Self {
            bullet: prefab_key(&text(object, 1)),
            cost: float(object, 2).unwrap_or(0.0),
            speed: float(object, 3).unwrap_or(50.0),
            gravity: float(object, 4).unwrap_or(-15.0),
            cooldown: float(object, 6).unwrap_or(0.0),
            bone: text(object, 8),
            lift: float(object, 11).unwrap_or(0.5),
            repeat: boolean(object, 13, false),
            life: float(object, 16).filter(|life| *life > 0.0),
            mask: object
                .get(18)
                .and_then(Value::as_object)
                .map(|flags| wholes(flags, 0))
                .unwrap_or_default(),
        }
    }

    /// Whether the engine runs all of it: no cost and no mask ([`Readiness::unread`]).
    #[must_use]
    pub fn runs_all(&self) -> bool {
        self.cost <= 0.0 && self.mask.is_empty()
    }
}

/// One entry of 0x382 f0, an `UpgradableModData` (FACT, the schema).
#[derive(Debug, Clone, PartialEq)]
pub struct NamedModifier {
    /// Field 0: its name ([`AbilityUse::USE_COST`], [`AbilityUse::COOLDOWN`], ...).
    pub name: String,
    /// Field 1 (default −1): its operation, as [`Modifier::op`] (INFERRED from the enum's
    /// place).
    pub op: i64,
    /// Field 2: its amount.
    pub amount: f32,
}

impl NamedModifier {
    /// The operation that adds its amount (INFERRED: [`Modifier::op`]'s Add).
    pub const ADD: i64 = 1;
    /// The operation that multiplies by its amount (INFERRED: [`Modifier::op`]'s Multiply).
    pub const MULTIPLY: i64 = 4;
    /// The operation that multiplies by 1 + the sum of the amounts (INFERRED: [`Modifier::op`]'s
    /// MultiplySum).
    pub const MULTIPLY_SUM: i64 = 0;
    /// The operation that overrides the value (INFERRED: [`Modifier::op`]'s Set).
    pub const SET: i64 = 2;

    /// `base` through the modifiers of `modifiers` named `name`, as `FUN_1407b7520` applies an
    /// item's 0x382 (FACT, the note's section 3.5): (base + add) × mul × mul, or an override
    /// value. Which op is which is INFERRED from the stat recompute's first stage
    /// (`FUN_1408f35b0`, docs/research/protocol-map/alive-and-stats.md section 3.2): the
    /// [`NamedModifier::ADD`]s add, the [`NamedModifier::MULTIPLY`]s multiply, the
    /// [`NamedModifier::MULTIPLY_SUM`]s give 1 + their sum, and a [`NamedModifier::SET`] replaces
    /// the result (the smallest of several); any other op is left out. With no such modifier it is
    /// `base`.
    #[must_use]
    pub fn apply(base: f64, name: &str, modifiers: &[Self]) -> f64 {
        let (mut add, mut product, mut sum, mut set) = (0.0, 1.0, 1.0, None::<f64>);
        for modifier in modifiers.iter().filter(|modifier| modifier.name == name) {
            let amount = f64::from(modifier.amount);
            match modifier.op {
                Self::ADD => add += amount,
                Self::MULTIPLY => product *= amount,
                Self::MULTIPLY_SUM => sum += amount,
                Self::SET => set = Some(set.map_or(amount, |set| set.min(amount))),
                _ => {}
            }
        }
        set.unwrap_or((base + add) * product * sum)
    }

    fn read(object: &Object<'_>) -> Self {
        Self {
            name: text(object, 0),
            op: whole(object, 1).unwrap_or(-1),
            amount: float(object, 2).unwrap_or(0.0),
        }
    }
}

/// A class prefab's abilities: its level lists (field 7, each entry's f1) in level order, then
/// its role lists f11, f12 and f13 (module docs), each once.
fn class_abilities(data: &[u8]) -> Vec<String> {
    let doc = binfab::parse_sections(data);
    let Some(root) = doc.root() else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let mut add = |path: String| {
        if !path.is_empty() && !out.contains(&path) {
            out.push(path);
        }
    };
    if let Some(Value::Map { entries, .. }) = root.get(7) {
        let mut levels: Vec<_> = entries.iter().collect();
        levels.sort_by_key(|(level, _)| *level);
        for (_, entry) in levels {
            if let Some(entry) = entry.as_sections().and_then(<[_]>::first) {
                paths(entry, 1).into_iter().for_each(&mut add);
            }
        }
    }
    for field in [11, 12, 13] {
        paths(root, field).into_iter().for_each(&mut add);
    }
    out
}

/// A class prefab's f30: the effects it puts on its player ([`AbilityUses::class_worn`]).
fn class_effects_worn(data: &[u8]) -> Vec<String> {
    let doc = binfab::parse_sections(data);
    doc.root().map(|root| paths(root, 30)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::write_install;
    use crate::binfab::{Element, Field};
    use crate::tables::effects;
    use crate::tables::effects::tests::{
        base, body, field, hit, int, ints_of, long, object, objects_of, prefab, real, sphere,
        string, strings_of,
    };
    use crate::tables::{ChannelRig, ClassChannels};
    use crate::{InstallOptions, tables};

    /// An ability item: the identity, the item, the equippable, then `uses`.
    fn item(uses: Vec<(u64, Vec<u8>)>) -> Vec<u8> {
        let mut components = vec![
            (0x62, body(vec![vec![]])),
            (0x68, body(vec![vec![]])),
            (0x82, body(vec![vec![int(0, 1)]])),
        ];
        components.extend(uses);
        prefab(components)
    }

    fn read(uses: Vec<(u64, Vec<u8>)>) -> AbilityUse {
        AbilityUse::read("abilities/zq/Use", &item(uses)).unwrap()
    }

    fn shooter(bullet: &'static str) -> (u64, Vec<u8>) {
        (
            SHOOTER_USE,
            body(vec![
                vec![],
                vec![
                    real(0, 90.0),
                    real(1, 0.5),
                    int(3, 2),
                    string(5, "zq_shoot"),
                    strings_of(8, &[bullet]),
                    int(10, 0),
                    int(17, 1),
                    long(19, 1.25),
                    string(24, "zq_bone"),
                ],
            ]),
        )
    }

    #[test]
    fn a_shooter_reads_its_fields_and_names_its_bullets() {
        let shot = read(vec![shooter("abilities/zq/Bullet")]);
        assert_eq!(shot.path, "abilities/zq/use");
        assert_eq!(shot.components, [0x62, 0x68, 0x82, SHOOTER_USE]);
        assert_eq!(shot.slot_type, Some(1));
        assert_eq!(
            shot.kind,
            UseKind::Shooter(Shooter {
                speed: 90.0,
                life: 0.5,
                cost: 2,
                state: "zq_shoot".into(),
                bullets: vec!["abilities/zq/bullet".into()],
                interruptible: false,
                cast_modifiers: Vec::new(),
                keep_shooting: true,
                fuel_type: 0,
                fuel_amount: 0.0,
                pierces_bodies: true,
                pierces_terrain: false,
                cooldown: 1.25,
                bone: "zq_bone".into(),
                lead: 0.0,
                charges: 1,
            })
        );
        assert_eq!(shot.kind.component(), Some(SHOOTER_USE));
        assert_eq!(shot.reaches(), ["abilities/zq/bullet"]);
    }

    #[test]
    fn a_summon_reads_its_fields_and_its_spawner_names_what_it_summons() {
        let slow = object(vec![int(0, 8), int(1, 4), real(2, 0.75)]);
        let summon = read(vec![
            (
                SUMMON_USE,
                body(vec![
                    vec![],
                    vec![
                        real(1, 3.0),
                        real(3, 1.5),
                        real(4, 12.0),
                        long(10, 2.5),
                        field(12, object(vec![objects_of(0, vec![slow])])),
                        int(13, 1),
                        string(14, "zq_idle"),
                        real(15, 2.0),
                        string(16, "$ZQ_AIM"),
                        int(17, 1),
                        int(19, 0),
                        int(20, 2),
                    ],
                ]),
            ),
            (
                tables::SPAWNER_COMPONENT,
                body(vec![vec![
                    string(0, "abilities/zq/Rock"),
                    int(1, 1),
                    int(2, -1),
                ]]),
            ),
        ]);
        let UseKind::Summon(fields) = &summon.kind else {
            panic!("{:?}", summon.kind)
        };
        assert_eq!(
            (
                fields.count,
                fields.range,
                fields.width,
                fields.cost,
                fields.cooldown,
                fields.release,
                fields.height,
                fields.use_target,
                fields.scale,
                fields.charges
            ),
            (1, 3.0, 1.5, 12.0, 2.5, 1, 2.0, true, false, 2)
        );
        assert_eq!(
            (fields.end_state.as_str(), fields.aim_marker.as_str()),
            ("zq_idle", "$ZQ_AIM")
        );
        assert_eq!(
            fields
                .cast_modifiers
                .iter()
                .map(|m| (m.stat, m.op, m.amount))
                .collect::<Vec<_>>(),
            [(8, 4, 0.75)]
        );
        let spawner = summon.spawner.as_ref().unwrap();
        assert_eq!(
            (spawner.prefab.as_str(), spawner.spawn_type, spawner.rank),
            ("abilities/zq/rock", 1, -1)
        );
        assert_eq!(summon.reaches(), ["abilities/zq/rock"]);
    }

    #[test]
    fn a_self_cast_reads_its_fields_its_finder_and_its_named_modifiers() {
        let finder = object(vec![
            field(0, Value::Signed(4)),
            field(
                1,
                object(vec![
                    string(0, "Chunk"),
                    field(1, object(vec![field(0, sphere(3.0))])),
                ]),
            ),
            field(2, object(vec![string(0, "Hostile")])),
            field(3, object(vec![string(0, "None")])),
        ]);
        let named = |name: &'static str, amount: f32| {
            object(vec![string(0, name), int(1, 4), real(2, amount)])
        };
        let cast = read(vec![
            (
                SELF_CAST_USE,
                body(vec![
                    vec![],
                    vec![
                        string(0, "zq_slam"),
                        strings_of(2, &["abilities/zq/Chill"]),
                        long(3, 9.0),
                        string(4, "$ZQ_READY"),
                        int(7, 25),
                        int(9, 1),
                        string(13, "$ZQ_DING"),
                        int(14, 1),
                        int(20, 0),
                        int(23, 3),
                    ],
                ]),
            ),
            (tables::FINDER_COMPONENT, body(vec![vec![field(6, finder)]])),
            (
                NAMED_MODIFIERS_COMPONENT,
                body(vec![vec![field(
                    0,
                    Value::Map {
                        entries: vec![
                            (0, named(AbilityUse::USE_COST, 0.5)),
                            (1, named(AbilityUse::COOLDOWN, 0.8)),
                        ],
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                )]]),
            ),
        ]);
        let UseKind::SelfCast(fields) = &cast.kind else {
            panic!("{:?}", cast.kind)
        };
        assert_eq!(fields.state, "zq_slam");
        assert_eq!(fields.effects, ["abilities/zq/chill"]);
        assert_eq!(
            (
                fields.cooldown,
                fields.cost,
                fields.deferred,
                fields.weapon_check,
                fields.field_20,
                fields.charges
            ),
            (9.0, 25, true, true, false, 3)
        );
        assert_eq!(
            (fields.cooldown_vfx.as_str(), fields.cooldown_sound.as_str()),
            ("$ZQ_READY", "$ZQ_DING")
        );
        let finder = cast.finder.as_ref().unwrap();
        assert_eq!(
            (finder.count, finder.shape, finder.filter.name()),
            (
                4,
                Some(tables::MeleeShape::Sphere { radius: 3.0 }),
                "Hostile"
            )
        );
        assert_eq!(
            cast.modifier(AbilityUse::USE_COST),
            Some(&NamedModifier {
                name: "useCost".into(),
                op: 4,
                amount: 0.5,
            })
        );
        assert_eq!(
            cast.modifier(AbilityUse::COOLDOWN).map(|m| m.amount),
            Some(0.8)
        );
        assert_eq!(cast.reaches(), ["abilities/zq/chill"]);
        // Left out: no cost, no cooldown, one charge, the effects' source rule on.
        let plain = read(vec![(SELF_CAST_USE, body(vec![vec![], vec![]]))]);
        let UseKind::SelfCast(fields) = &plain.kind else {
            panic!("{:?}", plain.kind)
        };
        assert_eq!(
            (
                fields.cost,
                fields.cooldown,
                fields.charges,
                fields.field_20
            ),
            (0, 0.0, 1, true)
        );
        assert!(plain.modifiers.is_empty() && plain.finder.is_none());
    }

    #[test]
    fn a_passive_names_the_effects_its_wearer_holds() {
        let passive = AbilityUse::read(
            "abilities/zq/passive",
            &prefab(vec![
                (0x62, body(vec![vec![]])),
                (0x82, body(vec![vec![int(0, 15)]])),
                (
                    ITEM_EFFECTS_USE,
                    body(vec![vec![strings_of(0, &["abilities/zq/Aura"])]]),
                ),
            ]),
        )
        .unwrap();
        assert_eq!(
            passive.kind,
            UseKind::ItemEffects(ItemEffects {
                effects: vec!["abilities/zq/aura".into()],
                casts: false,
            })
        );
        assert_eq!(passive.reaches(), ["abilities/zq/aura"]);
    }

    #[test]
    fn a_thrower_reads_its_fields_and_is_ready_only_when_the_engine_runs_all_of_it() {
        // Its own requirements 0x1DE come beside it, which its client checks.
        let thrower = |[predicted, fuel, field_22, charges, mask, bounce]: [i64; 6]| {
            let flags = |flag| object(vec![ints_of(0, if flag == 0 { &[] } else { &[1] })]);
            let fields = vec![
                string(0, "abilities/zq/Lob"),
                real(1, 12.0),
                real(2, -9.0),
                int(9, 1),
                real(10, 0.5),
                real(11, 60.0),
                int(12, predicted),
                long(16, 2.5),
                real(20, fuel as f32),
                int(22, field_22),
                field(24, flags(mask)),
                field(25, flags(bounce)),
                int(26, charges),
            ];
            AbilityUses::from_uses([read(vec![
                (THROWER_USE, body(vec![vec![], fields])),
                (REQUIREMENTS_COMPONENT, body(vec![vec![]])),
            ])])
        };
        let uses = thrower([1, 0, 0, 1, 0, 0]);
        let lob = uses.get("abilities/zq/use").unwrap();
        assert_eq!(
            lob.kind,
            UseKind::Thrower(Thrower {
                bullet: "abilities/zq/lob".into(),
                speed: 12.0,
                gravity: -9.0,
                consumes: true,
                slow: 0.5,
                cost: 60.0,
                predicted: true,
                cooldown: 2.5,
                fuel: 0.0,
                field_22: false,
                masks: [Vec::new(), Vec::new()],
                charges: 1,
                charge: None,
            })
        );
        assert_eq!(lob.reaches(), ["abilities/zq/lob"]);
        let lob = |components: Vec<(u64, Vec<u8>)>| {
            let prefab = tables::Prefab::read("abilities/zq/lob", &prefab(components)).unwrap();
            Prefabs::from_prefabs([prefab])
        };
        let projectile = (tables::PROJECTILE_COMPONENT, body(vec![vec![]]));
        let effects = lob(vec![projectile.clone()]);
        assert!(readiness_of(&uses, &effects).is_ready());
        // Its cost, five charges and a mask in f24 run; unpredicted, f22, fuel or f25 do not.
        assert!(readiness_of(&thrower([1, 0, 0, 5, 1, 0]), &effects).is_ready());
        for row in [
            [0, 0, 0, 1, 0, 0],
            [1, 0, 1, 1, 0, 0],
            [1, 3, 0, 1, 0, 0],
            [1, 0, 0, 1, 0, 1],
        ] {
            let readiness = readiness_of(&thrower(row), &effects);
            assert_eq!(readiness.unread, ["abilities/zq/use"], "{row:?}");
            assert!(!readiness.is_ready());
        }
        // Requirements in its chain run.
        let requirements = (REQUIREMENTS_COMPONENT, body(vec![vec![]]));
        let readiness = readiness_of(&uses, &lob(vec![projectile, requirements]));
        assert!(readiness.is_ready(), "{readiness:?}");
    }

    #[test]
    fn a_launcher_reads_its_fields_and_is_ready_only_without_a_cost_or_a_mask() {
        // Its rig 0x50 beside it; no gravity, so the schema's; a life of 0, so its projectile's.
        let launcher = |cost: f32, mask: &[i64]| {
            let fields = vec![
                string(1, "abilities/zq/Shell"),
                real(2, cost),
                real(3, 70.0),
                real(6, 0.9),
                string(8, "zq_snout"),
                real(11, -0.3),
                int(13, 1),
                real(16, 0.0),
                field(18, object(vec![ints_of(0, mask)])),
            ];
            let gun = (LAUNCHER_USE, body(vec![vec![], fields]));
            AbilityUses::from_uses([read(vec![(0x50, body(vec![vec![]])), gun])])
        };
        let uses = launcher(0.0, &[]);
        let gun = uses.get("abilities/zq/use").unwrap();
        assert_eq!(
            gun.kind,
            UseKind::Launcher(Launcher {
                bullet: "abilities/zq/shell".into(),
                cost: 0.0,
                speed: 70.0,
                gravity: -15.0,
                cooldown: 0.9,
                bone: "zq_snout".into(),
                lift: -0.3,
                repeat: true,
                life: None,
                mask: Vec::new(),
            })
        );
        assert_eq!(gun.reaches(), ["abilities/zq/shell"]);
        let projectile = (tables::PROJECTILE_COMPONENT, body(vec![vec![]]));
        let shell = tables::Prefab::read("abilities/zq/shell", &prefab(vec![projectile]));
        let effects = Prefabs::from_prefabs(shell);
        assert!(readiness_of(&uses, &effects).is_ready());
        for uses in [launcher(25.0, &[]), launcher(0.0, &[1])] {
            assert_eq!(readiness_of(&uses, &effects).unread, ["abilities/zq/use"]);
        }
    }

    /// A yaw's degrees follow its class's name and base, numbered from 0 again; a transform of
    /// another class keeps the fan off the engine.
    #[test]
    fn a_fan_reads_its_yaws_and_is_ready_only_with_the_transforms_the_engine_runs() {
        let number = |number, value| crate::binfab::Field { number, value };
        let transform = |class: &'static str, own: Vec<_>| {
            let mut fields = vec![
                number(0, Value::Bytes(class.as_bytes())),
                number(1, Value::Object(Object::default())),
            ];
            fields.extend(own);
            Value::Object(Object { fields })
        };
        let s2 = |items| Object {
            fields: vec![number(
                0,
                Value::Vector {
                    items,
                    element: Element::Composite(2),
                    header_extra: 0,
                },
            )],
        };
        let yaw = transform("yaw", vec![number(0, Value::Fixed32((-5f32).to_bits()))]);
        let runs = Fan::read(
            &Object::default(),
            &s2(vec![transform("identity", vec![]), yaw]),
        );
        assert_eq!(
            (runs.yaws.as_slice(), runs.unread),
            ([0.0, -5.0].as_slice(), false)
        );
        let odd = Fan::read(&Object::default(), &s2(vec![transform("roll", vec![])]));
        assert!(odd.unread);
        let ready = |fan| {
            let ability = AbilityUse {
                components: vec![FAN_USE],
                kind: UseKind::Fan(fan),
                ..AbilityUse::default()
            };
            Readiness::of(&ability, &Prefabs::default()).is_ready()
        };
        assert!(ready(runs) && !ready(odd));
    }

    /// A charged shooter's shot starts at its tier of key 0 and fires nothing without one, so such
    /// a use is not ready.
    #[test]
    fn a_charged_shooter_reads_its_tiers_by_key_and_is_ready_only_with_a_tier_at_key_0() {
        let tier = |percent: f32, bullet: &'static str, speed: f32| {
            object(vec![
                real(0, percent),
                string(1, bullet),
                real(2, speed),
                real(3, 40.0),
            ])
        };
        let charged = |keys: [u64; 3]| {
            let tiers = [
                tier(0.0, "abilities/zq/Low", 20.0),
                tier(40.0, "abilities/zq/mid", 35.0),
                tier(100.0, "abilities/zq/full", 150.0),
            ];
            let tiers = Value::Map {
                entries: keys.into_iter().zip(tiers).collect(),
                element: Element::Composite(2),
                header_extra: 0,
            };
            let slow = object(vec![int(0, 8), int(1, 4), real(2, 0.6)]);
            let fields = vec![
                field(0, tiers),
                real(8, 1.0),
                field(10, object(vec![objects_of(0, vec![slow])])),
                int(11, 1),
                long(14, 2.5),
            ];
            AbilityUses::from_uses([read(vec![(CHARGED_USE, body(vec![vec![], fields]))])])
        };
        let uses = charged([0, 1, 2]);
        let shot = uses.get("abilities/zq/use").unwrap();
        let UseKind::Charged(fields) = &shot.kind else {
            panic!("{:?}", shot.kind)
        };
        let tiers = fields.tiers.iter();
        let tiers: Vec<_> = tiers
            .map(|(key, t)| (*key, t.percent, t.speed, t.energy))
            .collect();
        let want = [
            (0, 0.0, 20.0, 40.0),
            (1, 40.0, 35.0, 40.0),
            (2, 100.0, 150.0, 40.0),
        ];
        assert_eq!(tiers, want);
        let [slow] = fields.cast_modifiers.as_slice() else {
            panic!("{:?}", fields.cast_modifiers)
        };
        assert_eq!((slow.stat, slow.op, slow.amount), (8, 4, 0.6));
        assert_eq!(
            (fields.full, fields.pierces_bodies, fields.pierces_terrain),
            (1.0, true, false)
        );
        assert_eq!((fields.meets_bodies, fields.cooldown), (true, 2.5));
        assert_eq!(shot.kind.component(), Some(CHARGED_USE));
        let bullets = ["abilities/zq/low", "abilities/zq/mid", "abilities/zq/full"];
        assert_eq!(shot.reaches(), bullets);
        let projectile = || prefab(vec![(tables::PROJECTILE_COMPONENT, body(vec![vec![]]))]);
        let bullets = bullets.map(|path| tables::Prefab::read(path, &projectile()).unwrap());
        let effects = Prefabs::from_prefabs(bullets);
        assert!(readiness_of(&uses, &effects).is_ready());
        let unready = readiness_of(&charged([1, 2, 3]), &effects);
        assert_eq!(unready.unread, ["abilities/zq/use"]);
    }

    /// Spit Fire's breath reads its tiers and reaches its shot, whose
    /// prestige nova sits behind a tag out of scope, so its chain stops there, and a `setnone`
    /// reads.
    #[test]
    fn a_breath_reads_its_tiers_and_its_chain_stops_at_a_tag_out_of_scope() {
        let tier = |need: f32, shot: &'static str, speed: f32| {
            object(vec![real(0, need), string(3, shot), real(6, speed)])
        };
        let breath = |needs: [f32; 2]| {
            let tiers = Value::Map {
                entries: vec![
                    (0, tier(needs[0], "", 0.0)),
                    (1, tier(needs[1], "abilities/zq/Shot", 60.0)),
                ],
                element: Element::Composite(2),
                header_extra: 0,
            };
            let fields = vec![field(0, tiers), int(7, 1), real(8, -1.0)];
            AbilityUses::from_uses([read(vec![(BREATH_USE, body(vec![vec![], fields]))])])
        };
        // A condition as the tree reads it: its class and base, then its own fields.
        let condition = |class: &'static str, own: Field<'static>| {
            let fields = vec![string(0, class), field(1, object(vec![])), own];
            Value::Sections(vec![Object { fields }, Object::default()])
        };
        let tags = |tag: &'static str| condition("tags", strings_of(0, &[tag]));
        let nova = |tag: &'static str| {
            let gate = vec![
                condition("setnone", objects_of(0, vec![tags("zq_cd")])),
                tags(tag),
            ];
            let arc = vec![
                field(15, object(vec![string(0, "Arc")])),
                strings_of(16, &["abilities/zq/bolt"]),
            ];
            let nova = prefab(vec![
                (tables::SPAWN_PREFABS_COMPONENT, body(vec![base(0.0), arc])),
                (
                    REQUIREMENTS_COMPONENT,
                    body(vec![vec![objects_of(0, gate)]]),
                ),
            ]);
            tables::Prefab::read("abilities/zq/nova", &nova).unwrap()
        };
        let second = object(vec![int(2, 150), string(20, "abilities/zq/apply")]);
        let shot = prefab(vec![(
            tables::PROJECTILE_COMPONENT,
            body(vec![vec![field(3, second)]]),
        )]);
        let list = &["abilities/zq/nova", "abilities/zq/cd"];
        let apply = prefab(vec![(
            tables::APPLY_EFFECTS_COMPONENT,
            body(vec![base(-1.0), vec![strings_of(0, list)]]),
        )]);
        let cooldown = prefab(vec![(tables::BARE_EFFECT_COMPONENT, body(vec![base(7.5)]))]);
        let bolt = prefab(vec![(tables::PROJECTILE_COMPONENT, body(vec![vec![]]))]);
        let chain = |tag| {
            let read = |path: &str, data: &[u8]| tables::Prefab::read(path, data).unwrap();
            Prefabs::from_prefabs([
                read("abilities/zq/shot", &shot),
                read("abilities/zq/apply", &apply),
                read("abilities/zq/cd", &cooldown),
                read("abilities/zq/bolt", &bolt),
                nova(tag),
            ])
        };
        let uses = breath([0.0, 3.0]);
        let used = uses.get("abilities/zq/use").unwrap();
        let UseKind::Breath(fields) = &used.kind else {
            panic!("{:?}", used.kind)
        };
        let tiers = fields.tiers.iter();
        let tiers: Vec<_> = tiers
            .map(|(key, t)| (*key, t.need, t.shot.as_str(), t.speed))
            .collect();
        assert_eq!(
            tiers,
            [(0, 0.0, "", 0.0), (1, 3.0, "abilities/zq/shot", 60.0)]
        );
        assert_eq!((fields.fuel_type, fields.spend), (1, -1.0));
        let shots = [2.0, 3.0, 6.0].map(|fuel| fields.tier(fuel).map(|(_, t)| t.shot.as_str()));
        assert_eq!(
            shots,
            [
                Some(""),
                Some("abilities/zq/shot"),
                Some("abilities/zq/shot")
            ]
        );
        assert_eq!(used.kind.component(), Some(BREATH_USE));
        assert_eq!(used.reaches(), ["abilities/zq/shot"]);
        // The nova's tag is out of scope: the chain holds the cooldown, not the nova's spawns.
        let effects = chain(OUT_OF_SCOPE_TAGS[0].0);
        let reach = effects.reach(used.reaches());
        let reached: Vec<&str> = reach.prefabs.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(
            reached,
            ["abilities/zq/shot", "abilities/zq/apply", "abilities/zq/cd"]
        );
        assert_eq!(reach.cut.len(), 1);
        assert!(readiness_of(&uses, &effects).is_ready());
        // Behind any other tag the nova is judged, its arc run on a player's chain.
        let judged = chain("zq_prestige");
        let reach = judged.reach(used.reaches()).prefabs;
        assert!(reach.iter().any(|p| p.path == "abilities/zq/nova"));
        let judged = readiness_of(&uses, &judged);
        assert!(judged.is_ready(), "{judged:?}");
        // No tier an empty pool fires.
        let unready = readiness_of(&breath([1.0, 3.0]), &effects);
        assert_eq!(unready.unread, ["abilities/zq/use"]);
        // The gate reads `setnone` over what it holds; over a class not read it is not read.
        let gate = &nova("zq_prestige").requirements.unwrap().conditions[0];
        let cd = Condition::Tags(vec!["zq_cd".into()]);
        assert_eq!(gate, &Condition::SetNone(vec![cd]));
        assert!(!Condition::SetNone(vec![Condition::Other("lootlevel".into())]).is_read());
    }

    #[test]
    fn a_melee_use_reads_past_tags_and_a_model_and_its_hits_count() {
        // Tags and a model come first, then a melee whose hit puts an effect on the target.
        let melee = read(vec![
            (tables::TAGS_COMPONENT, body(vec![vec![]])),
            (tables::MODEL_COMPONENT, body(vec![vec![]])),
            (
                tables::MELEE_COMPONENT,
                body(vec![
                    vec![],
                    vec![field(0, hit(40, 2.0, "abilities/zq/Bleed"))],
                ]),
            ),
        ]);
        assert!(matches!(melee.kind, UseKind::Melee(_)));
        assert_eq!(melee.hits.len(), 1);
        assert_eq!(melee.hits[0].2.hit.flat, 40);
        assert_eq!(melee.reaches(), ["abilities/zq/bleed"]);
        let nothing = read(Vec::new());
        assert_eq!(nothing.kind.component(), None);
        assert_eq!(nothing.kind, UseKind::None);
        assert!(AbilityUse::read("abilities/zq/x", b"not a prefab").is_none());
    }

    /// Install-gated: the Boomeranger's three keys, each with its bow's and its melee's slot; the
    /// other classes' pickers are bare.
    #[test]
    fn the_installs_pickers_are_the_boomerangers_three_keys() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let catalog = tables::ItemCatalog::load(&install).unwrap();
        let (uses, _) = AbilityUses::load(&install, &catalog, Vec::new()).unwrap();
        let (ruled, bare): (Vec<_>, Vec<_>) = uses
            .pickers()
            .partition(|(_, picker)| picker.rule.is_some());
        let row = |(path, picker): (&str, &Picker)| {
            let rule = picker.rule.as_ref().unwrap();
            assert_eq!((rule.weapon_slot, rule.class), (0, 9));
            assert!(uses.engine_ready(path));
            let name = path
                .strip_prefix("abilities/adventurer/revamp/")
                .unwrap()
                .to_owned();
            (
                name,
                picker.default,
                rule.picker_slot,
                rule.variants.clone(),
            )
        };
        let table: Vec<_> = ruled.into_iter().map(row).collect();
        let blade = "abilities/adventurer/revamp/basic_attack_melee";
        assert!(matches!(uses.get(blade).unwrap().kind, UseKind::Melee(_)));
        assert!(uses.engine_ready(blade));
        let want = |name: &str, bow, slot, melee| {
            (name.to_owned(), bow, slot, vec![(5, bow), (14, melee)])
        };
        assert_eq!(
            table,
            [
                want("basic_attack", 18, 17, 19),
                want("bomb", 51, 2, 52),
                want("boomerang", 23, 1, 39),
            ]
        );
        // All ready, the bard's since the 0x1CE its 0x12A wears runs; the ninja's plays
        // its sword.
        let unready = bare.iter().filter(|(path, _)| !uses.engine_ready(path));
        let unready: Vec<&str> = unready.map(|(path, _)| *path).collect();
        assert_eq!((bare.len(), unready), (11, Vec::<&str>::new()));
        let ninja = uses.picker("abilities/neonninja/basic_attack").unwrap();
        assert_eq!((ninja.default, ninja.weapon_slot()), (18, 0));
    }

    #[test]
    fn a_class_lists_its_level_abilities_then_its_role_lists_once() {
        let level = |paths: &[&'static str]| object(vec![strings_of(1, paths), string(4, "")]);
        let class = crate::binfab::encode_sections(&[Object {
            fields: vec![
                string(0, "$DisplayName_Zq"),
                field(
                    7,
                    Value::Map {
                        entries: vec![
                            (3, level(&["abilities/zq/Cast"])),
                            (1, level(&["abilities/zq/shoot", "abilities/zq/passive"])),
                            (2, level(&[])),
                        ],
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                ),
                strings_of(11, &["abilities/zq/cast", "abilities/zq/dash"]),
                strings_of(12, &["abilities/zq/passive"]),
                strings_of(13, &["abilities/zq/ultimate"]),
            ],
        }]);
        assert_eq!(
            class_abilities(&class),
            [
                "abilities/zq/shoot",
                "abilities/zq/passive",
                "abilities/zq/cast",
                "abilities/zq/dash",
                "abilities/zq/ultimate"
            ]
        );
        assert!(class_abilities(&[]).is_empty());
    }

    #[test]
    fn the_readiness_lists_do_not_overlap_and_give_each_entry_a_reason() {
        let ignored: Vec<u64> = IGNORED.iter().map(|(kind, _)| *kind).collect();
        let passive: Vec<u64> = PASSIVE.iter().map(|(kind, _)| *kind).collect();
        let all: Vec<u64> = RUN
            .iter()
            .chain(&ignored)
            .chain(&passive)
            .copied()
            .collect();
        let unique: BTreeSet<u64> = all.iter().copied().collect();
        assert_eq!(unique.len(), all.len(), "a kind in two lists");
        // Each reason carries its mark.
        for (kind, why) in IGNORED.iter().chain(&PASSIVE) {
            assert!(
                ["FACT", "OBSERVED", "INFERRED", "UNKNOWN", "ours"]
                    .iter()
                    .any(|mark| why.contains(mark)),
                "{kind:#x}: {why}"
            );
        }
        // The uses it runs are kinds it runs, but a melee's, a teleport's or a charge's, a charged
        // shooter's, a blast leap's, a channel's, a breath's, a multishot's, a blink's, a
        // grapple's, an animated use's and a charged throw's own (`RUN_USES`); so are both swaps.
        let own = [
            tables::MELEE_COMPONENT,
            DASH_COMPONENT,
            CHARGED_USE,
            BLAST_LEAP_USE,
            CHANNEL_USE,
            BREATH_USE,
            MULTISHOT_USE,
            BLINK_USE,
            GRAPPLE_USE,
            ANIMATED_USE,
            CHARGED_THROW_USE,
        ];
        assert!(
            RUN_USES
                .iter()
                .all(|kind| RUN.contains(kind) || own.contains(kind))
        );
        // A 0x78 down a chain is no kind it runs.
        assert!(!RUN.contains(&DASH_COMPONENT));
        assert_eq!(KindList::of(tables::MELEE_COMPONENT), KindList::Unknown);
        assert_eq!(KindList::of(tables::SWAP_COMPONENT), KindList::Run);
        assert_eq!(KindList::of(tables::SLOT_SWAP_COMPONENT), KindList::Run);
        assert_eq!(KindList::of(SUMMON_USE), KindList::Run);
        assert_eq!(KindList::of(0x1F4), KindList::Ignored);
        assert_eq!(KindList::of(0x4A), KindList::Passive);
        assert_eq!(KindList::of(0x7E2), KindList::Unknown);
    }

    /// The made-up chain of a self-cast: its item, an applier and a snare.
    fn chain() -> (AbilityUses, Vec<tables::Prefab>) {
        let cast = read(vec![(
            SELF_CAST_USE,
            body(vec![vec![], vec![strings_of(2, &["abilities/zq/applier"])]]),
        )]);
        let applier = tables::Prefab::read(
            "abilities/zq/applier",
            &prefab(vec![
                (0x2E, body(vec![vec![]])),
                (
                    tables::APPLY_EFFECTS_COMPONENT,
                    body(vec![
                        base(-1.0),
                        vec![strings_of(0, &["abilities/zq/snare"])],
                    ]),
                ),
                (0x104, body(vec![vec![]])),
            ]),
        )
        .unwrap();
        let snare = tables::Prefab::read(
            "abilities/zq/snare",
            &prefab(vec![
                (tables::STAT_EFFECT_COMPONENT, body(vec![base(2.0)])),
                (0x16A, body(vec![vec![]])),
            ]),
        )
        .unwrap();
        (AbilityUses::from_uses([cast]), vec![applier, snare])
    }

    /// The readiness of the ability `abilities/zq/use` of `uses` against `effects`.
    fn readiness_of(uses: &AbilityUses, effects: &Prefabs) -> Readiness {
        uses.clone()
            .with_readiness(effects)
            .readiness("abilities/zq/use")
            .cloned()
            .unwrap()
    }

    #[test]
    fn an_ability_is_engine_ready_only_when_its_whole_chain_is_listed() {
        let (uses, prefabs) = chain();
        let effects = Prefabs::from_prefabs(prefabs.clone());
        let readiness = readiness_of(&uses, &effects);
        assert_eq!(readiness.use_kind, Some(SELF_CAST_USE));
        assert_eq!(readiness.kinds[&0x104], KindList::Passive);
        assert_eq!(readiness.kinds[&0x16A], KindList::Passive);
        assert_eq!(
            readiness.kinds[&tables::STAT_EFFECT_COMPONENT],
            KindList::Run
        );
        assert!(readiness.is_ready(), "{readiness:?}");
        let assessed = uses.clone().with_readiness(&effects);
        assert!(assessed.engine_ready("Abilities/Zq/Use"));
        assert!(!assessed.engine_ready("abilities/zq/other"));
        assert_eq!(assessed.engine_ready_count(), 1);
        // Not assessed, nothing is ready.
        assert!(!uses.engine_ready("abilities/zq/use"));
        // A kind in no list, anywhere in the chain, makes it not ready.
        let mut odd = prefabs.clone();
        odd[1].components.push(0x7E2);
        let readiness = readiness_of(&uses, &Prefabs::from_prefabs(odd));
        assert_eq!(readiness.unknown().collect::<Vec<_>>(), [0x7E2]);
        assert!(!readiness.is_ready());
        // So does a pull but toward its caster, which would land on mobs; a mob's chain, landing
        // it on players, runs it.
        let pulling = |mode| {
            let mut pulling = prefabs.clone();
            pulling[1].components.push(tables::PULL_COMPONENT);
            let effect = pulling[1].effect.as_mut().unwrap();
            let pull = tables::Pull {
                inner: 0.5,
                outer: 10.0,
                speed: 25.0,
                ramp: 0.5,
                mode,
                path: -1,
            };
            (effect.component, effect.detail) = (tables::PULL_COMPONENT, EffectDetail::Pull(pull));
            Prefabs::from_prefabs(pulling)
        };
        assert!(!readiness_of(&uses, &pulling(2)).is_ready());
        assert!(readiness_of(&uses, &pulling(0)).is_ready());
        assert!(Readiness::of_chain("abilities/zq/applier", &pulling(2)).chain_ready());
        // So does a prefab the item names that the install lacks, or one never read, but not one
        // only a 0x5C's list names, which is skipped.
        let effects =
            Prefabs::from_prefabs(prefabs[..1].to_vec()).with_missing(["abilities/zq/snare"]);
        let readiness = readiness_of(&uses, &effects);
        assert!(readiness.missing.is_empty() && readiness.skipped == ["abilities/zq/snare"]);
        assert!(readiness.is_ready());
        let readiness = readiness_of(&uses, &Prefabs::default());
        assert_eq!(readiness.missing, ["abilities/zq/applier"]);
        assert!(!readiness.is_ready());
        // A use the engine does not run, even with a chain it would.
        let other =
            AbilityUses::from_uses([read(vec![(tables::SLOT_SWAP_COMPONENT, body(vec![]))])]);
        assert!(!readiness_of(&other, &Prefabs::default()).is_ready());
        // A melee use alone, which a swing runs, and one whose own hit's f16 its strike puts on;
        // a 0x6C down a chain is no use.
        let melee = read(vec![(tables::MELEE_COMPONENT, body(vec![]))]);
        assert!(Readiness::of(&melee, &Prefabs::default()).is_ready());
        let bleeds = body(vec![
            vec![],
            vec![field(0, hit(40, 2.0, "abilities/zq/bleed"))],
        ]);
        let bleeds = read(vec![(tables::MELEE_COMPONENT, bleeds)]);
        let bleed = tables::Prefab {
            path: "abilities/zq/bleed".to_owned(),
            ..tables::Prefab::default()
        };
        let chain = Prefabs::from_prefabs([bleed]);
        assert!(Readiness::of(&bleeds, &chain).is_ready());
        let minion = tables::Prefab {
            path: "abilities/zq/minion".to_owned(),
            components: vec![tables::MELEE_COMPONENT],
            ..tables::Prefab::default()
        };
        let shooter = AbilityUse {
            components: vec![SHOOTER_USE],
            kind: UseKind::Shooter(Shooter {
                bullets: vec![minion.path.clone()],
                ..Shooter::default()
            }),
            ..AbilityUse::default()
        };
        let chain = Prefabs::from_prefabs([minion]);
        assert!(!Readiness::of(&shooter, &chain).is_ready());
        // A finder of a class the engine does not run.
        let finder = object(vec![
            field(
                1,
                object(vec![
                    string(0, "Chunk"),
                    field(1, object(vec![field(0, sphere(2.0))])),
                ]),
            ),
            field(2, object(vec![string(0, "zqvalidtarget")])),
        ]);
        let tagged = AbilityUses::from_uses([read(vec![
            (SELF_CAST_USE, body(vec![vec![], vec![]])),
            (tables::FINDER_COMPONENT, body(vec![vec![field(6, finder)]])),
        ])]);
        let readiness = readiness_of(&tagged, &Prefabs::default());
        assert!(
            readiness
                .unknown_classes
                .contains(&"zqvalidtarget".to_owned()),
            "{readiness:?}"
        );
        assert!(readiness.shapeless.is_empty());
        assert!(!readiness.is_ready());
        // A 0x5C's s1.f7 is run.
        let mut second = prefabs.clone();
        if let Some(tables::Effect {
            detail: EffectDetail::Apply(apply),
            ..
        }) = &mut second[0].effect
        {
            apply.field_7.push("abilities/zq/snare".to_owned());
        }
        let readiness = readiness_of(&uses, &Prefabs::from_prefabs(second));
        assert!(readiness.unread.is_empty(), "{readiness:?}");
        // A drain on its player is read when it takes energy, not health.
        let drains = |drain: tables::Drain| {
            let mut drains = prefabs.clone();
            drains[1].components[0] = tables::DRAIN_COMPONENT;
            if let Some(effect) = &mut drains[1].effect {
                effect.component = tables::DRAIN_COMPONENT;
                effect.detail = EffectDetail::Drain(drain);
            }
            readiness_of(&uses, &Prefabs::from_prefabs(drains)).unread
        };
        let energy = tables::Drain {
            energy: (5, 0.0, true),
            ..tables::Drain::default()
        };
        assert!(drains(energy).is_empty());
        let health = tables::Drain {
            health: 5,
            ..tables::Drain::default()
        };
        assert_eq!(drains(health), ["abilities/zq/snare"]);
    }

    #[test]
    fn a_chain_is_ready_only_with_the_brains_places_and_conditions_the_engine_runs() {
        let (uses, prefabs) = chain();
        let with = |change: &dyn Fn(&mut tables::Prefab)| {
            let mut changed = prefabs.clone();
            change(&mut changed[1]);
            readiness_of(&uses, &Prefabs::from_prefabs(changed))
        };
        let minion = |class: &'static str| {
            move |snare: &mut tables::Prefab| {
                snare.components.extend([0x02, 0x56, 0xDE]);
                snare.health = Some(1.0);
                snare.behaviour = Some(tables::Behaviour {
                    class: class.into(),
                    ..tables::Behaviour::DEFAULT
                });
            }
        };
        assert!(with(&minion("Turret")).is_ready());
        // The Tomb Raiser's pet3's brain is known, a walker that waits
        // on its sequences as a `minionMelee`; a mob's ranged brain on a minion is not.
        let (melee, shooter) = (with(&minion("minionMelee")), with(&minion("minionShooter")));
        assert!(shooter.unknown_classes.is_empty(), "{shooter:?}");
        assert_eq!(shooter.unread, melee.unread);
        assert_eq!(
            with(&minion("shooterBasic")).unknown_classes,
            ["shooterBasic"]
        );
        // A minion's kind on what is no minion does not run.
        let bodied = with(&|snare| {
            snare.components.push(0x02);
            snare.health = Some(1.0);
        });
        assert_eq!(bodied.unread, ["abilities/zq/snare"]);
        let gated = |condition: Condition| {
            with(&|snare| {
                snare.components.push(REQUIREMENTS_COMPONENT);
                snare.requirements = Some(tables::Requirements {
                    conditions: vec![condition.clone()],
                    of_controller: false,
                });
            })
        };
        let rank = Condition::PowerRank {
            low: 0,
            high: 9,
            mode: 2,
        };
        assert!(gated(rank).is_ready());
        let zoned = gated(Condition::Other("lootlevel".into()));
        assert_eq!(zoned.unknown_classes, ["lootlevel"]);
        // A gate of a root out of scope never holds, so it asks for nothing, under a `setall` too.
        let prestige = Condition::Other("activeclass".into());
        assert!(gated(prestige.clone()).is_ready());
        assert!(gated(Condition::SetAll(vec![prestige])).is_ready());
        let unread = Condition::SetAll(vec![Condition::Other("lootlevel".into())]);
        assert_eq!(gated(unread).unknown_classes, ["lootlevel"]);
        // A pick runs with its fields' defaults alone, and a chain goes on through its entries.
        let pick = |as_hit: bool, entry: &str| {
            let mut changed = prefabs.clone();
            changed[1].effect = Some(tables::Effect {
                component: tables::RANDOM_EFFECT_COMPONENT,
                detail: EffectDetail::Random(tables::RandomEffect {
                    entries: vec![(entry.to_owned(), 1.0)],
                    as_hit,
                    field_2: true,
                    unique: false,
                }),
                ..changed[1].effect.clone().unwrap()
            });
            changed[1].components.push(tables::RANDOM_EFFECT_COMPONENT);
            readiness_of(&uses, &Prefabs::from_prefabs(changed))
        };
        assert!(pick(true, "abilities/zq/snare").is_ready());
        assert_eq!(
            pick(false, "abilities/zq/snare").unread,
            ["abilities/zq/snare"]
        );
        assert_eq!(
            pick(true, "abilities/zq/gone").missing,
            ["abilities/zq/gone"]
        );
        // A drop runs whole, and a scale as what a pickup puts on its taker or a self-cast on its
        // own player.
        let turned = |prefab: &mut tables::Prefab, component, detail| {
            prefab.components.push(component);
            let base = prefab.effect.take().unwrap().base;
            prefab.effect = Some(tables::Effect {
                component,
                base,
                detail,
            });
        };
        let scale = EffectDetail::Resize {
            factor: 2.0,
            other_parts: false,
        };
        let dropped = |unread: bool| {
            let mut changed = prefabs.clone();
            let mut grown = changed[1].clone();
            grown.path = "abilities/zq/grown".into();
            turned(&mut grown, tables::RESIZE_COMPONENT, scale.clone());
            let drop = tables::PickupDrop {
                item: "abilities/zq/item".into(),
                unread,
                ..tables::PickupDrop::default()
            };
            let drop = EffectDetail::Drop(drop);
            turned(&mut changed[1], tables::DROP_COMPONENT, drop);
            changed.push(grown);
            changed.push(tables::Prefab {
                path: "abilities/zq/item".into(),
                components: vec![tables::PICKUP_COMPONENT],
                pickup_effects: vec!["abilities/zq/grown".into()],
                ..tables::Prefab::default()
            });
            readiness_of(&uses, &Prefabs::from_prefabs(changed))
        };
        assert!(dropped(false).is_ready());
        assert_eq!(dropped(true).unread, ["abilities/zq/snare"]);
        let own = with(&|snare| turned(snare, tables::RESIZE_COMPONENT, scale.clone()));
        assert!(own.is_ready());
        // A 0x11A spawns at its holder or throws from it.
        let spawner = |place: &'static str| {
            let body = body(vec![
                base(0.0),
                vec![field(15, object(vec![string(0, place)]))],
            ]);
            let read = tables::Prefab::read("abilities/zq/snare", &prefab(vec![(0x11A, body)]));
            let effects = Prefabs::from_prefabs([prefabs[0].clone(), read.unwrap()]);
            readiness_of(&uses, &effects)
        };
        assert!(spawner("basic").is_ready() && spawner("RandomVelocity").is_ready());
        assert!(spawner("Ring").is_ready());
        assert_eq!(spawner("Line").unknown_classes, ["Line"]);
        // A minion's brain ability is part of its chain, and a turret's shoots alone.
        let armed = |class: &'static str| {
            let mut changed = prefabs.clone();
            minion("turret")(&mut changed[1]);
            changed[1].sequences = vec![tables::Sequence {
                abilities: vec!["abilities/zq/shoot".into()],
                weight: 1,
                condition: None,
            }];
            let body = body(vec![vec![field(0, object(vec![string(0, class)]))]]);
            let read = tables::Prefab::read("abilities/zq/shoot", &prefab(vec![(0x11E, body)]));
            changed.push(read.unwrap());
            readiness_of(&uses, &Prefabs::from_prefabs(changed))
        };
        assert!(armed("Shoot").is_ready());
        assert_eq!(armed("AreaPhysics").unread, ["abilities/zq/shoot"]);
        // A walker runs its sequences of whole `AreaPhysics` swings and the stat effects of its
        // spawn's f14.
        let swing = tables::BrainSwing::default();
        let walking = |change: &dyn Fn(&mut [tables::Prefab])| {
            let mut changed = prefabs.clone();
            minion("meleeBasic")(&mut changed[1]);
            changed[1].sequences = vec![tables::Sequence {
                abilities: vec!["abilities/zq/peck".into()],
                weight: 1,
                condition: None,
            }];
            changed.push(tables::Prefab {
                path: "abilities/zq/peck".into(),
                components: vec![tables::MELEE_COMPONENT, tables::BRAIN_USE_COMPONENT],
                brain_use: Some("AreaPhysics".into()),
                melee: Some(tables::MeleeVolume {
                    shape: tables::MeleeShape::Sphere { radius: 1.0 },
                    bone: None,
                }),
                swing: Some(Box::new(swing.clone())),
                ..tables::Prefab::default()
            });
            change(&mut changed);
            readiness_of(&uses, &Prefabs::from_prefabs(changed))
        };
        assert!(walking(&|_| ()).is_ready());
        let unread = walking(&|chain| chain[2].swing.as_mut().unwrap().unread = true);
        assert_eq!(
            unread.unknown().collect::<Vec<_>>(),
            [tables::MELEE_COMPONENT]
        );
        let two = walking(&|chain| chain[1].sequences.push(chain[1].sequences[0].clone()));
        assert!(two.is_ready());
        let gated = walking(&|chain| {
            chain[1].sequences[0].condition = Some(Condition::Other("tags".into()));
        });
        assert!(gated.unread.contains(&"abilities/zq/snare".to_owned()));
    }

    #[test]
    fn a_held_trigger_is_ready_only_with_every_field_run_and_any_effect_at_its_death() {
        let (uses, prefabs) = chain();
        let holding = |every: i64, lit: (u64, Vec<u8>)| {
            let s1 = vec![string(0, "abilities/zq/lit")];
            let held = body(vec![base(-1.0), s1, vec![int(2, 1), int(23, every)]]);
            let held = prefab(vec![(tables::TRIGGER_COMPONENT, held)]);
            let held = tables::Prefab::read("abilities/zq/snare#0", &held).unwrap();
            let mut holder = prefabs[1].clone();
            holder.at_spawn = Some(tables::AtSpawn {
                inline: vec![tables::InlineEffect {
                    class: "combateventeffectspawner".into(),
                    effects: Vec::new(),
                    prefab: Some(Box::new(held)),
                }],
                effects: Vec::new(),
            });
            let lit = tables::Prefab::read("abilities/zq/lit", &prefab(vec![lit])).unwrap();
            let effects = Prefabs::from_prefabs([prefabs[0].clone(), holder, lit]);
            readiness_of(&uses, &effects)
        };
        let places = vec![field(15, object(vec![string(0, "basic")]))];
        let spawn = || (0x11A, body(vec![base(0.0), places.clone()]));
        assert!(holding(1, spawn()).is_ready() && holding(2, spawn()).is_ready());
        let never = holding(0, spawn());
        assert_eq!(never.unread, ["abilities/zq/snare"]);
        // Any effect runs on its dead holder.
        let stats = (tables::STAT_EFFECT_COMPONENT, body(vec![base(2.0)]));
        assert!(holding(1, stats).is_ready());
    }

    #[test]
    fn an_ability_that_reaches_a_file_that_does_not_parse_is_not_ready() {
        let (uses, _) = chain();
        let effects = Prefabs::load(["abilities/zq/applier".to_owned()], |path| {
            Ok(effects::Fetched::of(path, Some(b"not a prefab")))
        })
        .expect("no read fails");
        assert_eq!(
            effects.unreadable().collect::<Vec<_>>(),
            ["abilities/zq/applier"]
        );
        let readiness = readiness_of(&uses, &effects);
        assert_eq!(readiness.unreadable, ["abilities/zq/applier"]);
        assert!(readiness.missing.is_empty() && readiness.unknown().next().is_none());
        assert!(!readiness.is_ready());
        // As built for a test, the same.
        let effects = Prefabs::default().with_unreadable(["abilities/zq/applier"]);
        assert!(!readiness_of(&uses, &effects).is_ready());
    }

    #[test]
    fn an_item_whose_only_other_component_is_an_effect_has_no_use_the_engine_begins() {
        // A stat effect is a kind the engine runs, but not a use it begins.
        let odd = read(vec![(tables::STAT_EFFECT_COMPONENT, body(vec![base(1.0)]))]);
        assert_eq!(odd.kind, UseKind::Other(tables::STAT_EFFECT_COMPONENT));
        let uses = AbilityUses::from_uses([odd]);
        let readiness = readiness_of(&uses, &Prefabs::default());
        assert_eq!(
            readiness.kinds[&tables::STAT_EFFECT_COMPONENT],
            KindList::Run
        );
        assert_eq!(readiness.unknown().count(), 0);
        assert!(!readiness.is_ready());
        // An item that does not parse keeps no use.
        assert!(
            !readiness_of(
                &AbilityUses::from_uses([AbilityUse {
                    path: "abilities/zq/use".into(),
                    ..AbilityUse::default()
                }]),
                &Prefabs::default()
            )
            .is_ready()
        );
    }

    #[test]
    fn a_finder_or_an_explosion_without_a_shape_keeps_an_ability_off_the_engine() {
        // The item's own finder of kind 0.
        let finder = object(vec![
            field(
                1,
                object(vec![
                    string(0, "Chunk"),
                    field(1, object(vec![field(0, object(vec![int(0, 0)]))])),
                ]),
            ),
            field(2, object(vec![string(0, "Hostile")])),
            field(3, object(vec![string(0, "Random")])),
        ]);
        let blind = AbilityUses::from_uses([read(vec![
            (SELF_CAST_USE, body(vec![vec![], vec![]])),
            (tables::FINDER_COMPONENT, body(vec![vec![field(6, finder)]])),
        ])]);
        let readiness = readiness_of(&blind, &Prefabs::default());
        assert!(readiness.unknown_classes.is_empty(), "{readiness:?}");
        assert_eq!(readiness.shapeless, ["abilities/zq/use"]);
        assert!(!readiness.is_ready());
        // An explosion the chain spawns, of an unknown kind; a projectile may have none.
        let cast = AbilityUses::from_uses([read(vec![(
            SELF_CAST_USE,
            body(vec![vec![], vec![strings_of(2, &["abilities/zq/boom"])]]),
        )])]);
        let boom = |kind: i64| {
            tables::Prefab::read(
                "abilities/zq/boom",
                &prefab(vec![
                    (
                        tables::EXPLOSION_COMPONENT,
                        body(vec![vec![field(
                            2,
                            object(vec![int(0, kind), real(1, 2.0)]),
                        )]]),
                    ),
                    (
                        tables::PROJECTILE_COMPONENT,
                        body(vec![vec![field(18, object(vec![int(0, 0)]))]]),
                    ),
                ]),
            )
            .unwrap()
        };
        let readiness = readiness_of(&cast, &Prefabs::from_prefabs([boom(9)]));
        assert_eq!(readiness.shapeless, ["abilities/zq/boom"]);
        assert!(!readiness.is_ready());
        let readiness = readiness_of(&cast, &Prefabs::from_prefabs([boom(1)]));
        assert!(readiness.is_ready(), "{readiness:?}");
    }

    #[test]
    fn a_0x108_with_its_shape_on_a_bone_is_refused() {
        let cast = AbilityUses::from_uses([read(vec![(
            SELF_CAST_USE,
            body(vec![vec![], vec![strings_of(2, &["abilities/zq/aura"])]]),
        )])]);
        let unread = |bone: &'static str| {
            let sections = body(vec![vec![], vec![], vec![string(0, bone)]]);
            let data = prefab(vec![(tables::PULSE_COMPONENT, sections)]);
            let aura = tables::Prefab::read("abilities/zq/aura", &data).unwrap();
            readiness_of(&cast, &Prefabs::from_prefabs([aura])).unread
        };
        // A player's, as trvd poses no player (a mob's runs).
        assert_eq!(unread("AP_hand"), ["abilities/zq/use"]);
        assert!(unread("").is_empty());
    }

    #[test]
    fn named_modifiers_pass_a_self_casts_cost_and_cooldown_through() {
        let named = |name: &str, op: i64, amount: f32| NamedModifier {
            name: name.into(),
            op,
            amount,
        };
        let UseKind::SelfCast(cast) = read(vec![(
            SELF_CAST_USE,
            body(vec![vec![], vec![long(3, 8.0), int(7, 40)]]),
        )])
        .kind
        else {
            panic!("no self-cast")
        };
        assert_eq!((cast.cost_with(&[]), cast.cooldown_with(&[])), (40.0, 8.0));
        // (40 + 10) × 0.5 × (1 + 0.25 + 0.25); another name and an unknown op are left out.
        let modifiers = [
            named(AbilityUse::USE_COST, NamedModifier::ADD, 10.0),
            named(AbilityUse::USE_COST, NamedModifier::MULTIPLY, 0.5),
            named(AbilityUse::USE_COST, NamedModifier::MULTIPLY_SUM, 0.25),
            named(AbilityUse::USE_COST, NamedModifier::MULTIPLY_SUM, 0.25),
            named(AbilityUse::USE_COST, 6, 1.0),
            named("zqOther", NamedModifier::ADD, 99.0),
        ];
        assert_eq!(cast.cost_with(&modifiers), 37.5);
        assert_eq!(cast.cooldown_with(&modifiers), 8.0);
        // A Set overrides, the smallest of several.
        let set = [
            named(AbilityUse::COOLDOWN, NamedModifier::ADD, 1.0),
            named(AbilityUse::COOLDOWN, NamedModifier::SET, 5.0),
            named(AbilityUse::COOLDOWN, NamedModifier::SET, 3.0),
        ];
        assert_eq!(cast.cooldown_with(&set), 3.0);
    }

    /// A class bar's held channel is a use the engine reads whole, posed on
    /// its class's rig, on the rig a self-cast of the bar's polymorph puts it in, and on a second
    /// class's own rig; one spending health a tick is not.
    #[test]
    fn a_held_channel_is_engine_ready_and_posed_on_each_rig_its_classes_play_it_on() {
        let slow = object(vec![int(0, 8), int(1, 4), real(2, 0.6)]);
        let channel = |health: f32| {
            item(vec![(
                CHANNEL_USE,
                body(vec![
                    vec![],
                    vec![
                        string(0, "s"),
                        string(3, "b"),
                        field(6, hit(10, 0.0, "")),
                        real(7, 0.25),
                        field(14, object(vec![objects_of(0, vec![slow.clone()])])),
                        field(15, object(vec![int(0, 4), real(1, 1.0), real(2, 5.0)])),
                        real(23, health),
                        int(24, 1),
                    ],
                ]),
            )])
        };
        let class = |skeleton: &'static str, set: &'static str, bar: &[&'static str]| {
            let level = object(vec![strings_of(1, bar)]);
            crate::binfab::encode_sections(&[Object {
                fields: vec![
                    string(4, skeleton),
                    string(5, set),
                    field(
                        7,
                        Value::Map {
                            entries: vec![(1, level)],
                            element: Element::Composite(2),
                            header_extra: 0,
                        },
                    ),
                ],
            }])
        };
        let form = prefab(vec![(
            0x1AA,
            body(vec![
                base(15.0),
                vec![string(1, "zq_form.gsf"), string(2, "zq_form.skeleton.gr2")],
            ]),
        )]);
        let bar = [
            "abilities/zq/flame",
            "abilities/zq/form",
            "abilities/zq/costly",
        ];
        let dir = tempfile::tempdir().expect("tempdir");
        write_install(
            dir.path(),
            &[
                (
                    "prefabs/class/zq.binfab",
                    class("zq.skeleton.gr2", "Zq.gsf", &bar),
                ),
                (
                    "prefabs/class/zq_ultimate.binfab",
                    class("zq_big.skeleton.gr2", "zq_big.gsf", &bar[..1]),
                ),
                ("prefabs/abilities/zq/flame.binfab", channel(0.0)),
                ("prefabs/abilities/zq/costly.binfab", channel(5.0)),
                (
                    "prefabs/abilities/zq/form.binfab",
                    item(vec![(
                        SELF_CAST_USE,
                        body(vec![
                            vec![],
                            vec![strings_of(2, &["abilities/zq/form_effect"])],
                        ]),
                    )]),
                ),
                ("prefabs/abilities/zq/form_effect.binfab", form),
            ],
        );
        let options = InstallOptions {
            cache_budget_bytes: 0,
            verify_hashes: true,
        };
        let install = crate::Install::open_with(dir.path(), options).expect("open");
        let catalog = ItemCatalog::load(&install).expect("catalog");
        let (uses, effects) = AbilityUses::load(&install, &catalog, Vec::new()).expect("load");
        let flame = uses.get("abilities/zq/flame").expect("held");
        let UseKind::Channel(held) = &flame.kind else {
            panic!("{:?}", flame.kind)
        };
        assert_eq!(
            (held.state.as_str(), held.period, held.at_event),
            ("s", 0.25, true)
        );
        assert_eq!(
            held.mods
                .iter()
                .map(|m| (m.stat, m.amount))
                .collect::<Vec<_>>(),
            [(8, 0.6)]
        );
        assert!(uses.engine_ready(&flame.path));
        let costly = uses.readiness("abilities/zq/costly").expect("held");
        assert!(!costly.is_ready() && costly.unread == ["abilities/zq/costly"]);
        let (rigs, sets) = ClassChannels::rigs(&install, &uses, &effects).expect("rigs");
        let rig = |skeleton: &str, set: &str| ChannelRig {
            ability: flame.path.clone(),
            skeleton: skeleton.to_owned(),
            set: set.to_owned(),
        };
        assert_eq!(
            rigs,
            [
                rig("zq.skeleton.gr2", "zq.gsf"),
                rig("zq_big.skeleton.gr2", "zq_big.gsf"),
                rig("zq_form.skeleton.gr2", "zq_form.gsf"),
            ]
        );
        assert_eq!(sets.get("zq").map(String::as_str), Some("zq.gsf"));
        assert_eq!(
            sets.get("zq_ultimate").map(String::as_str),
            Some("zq_big.gsf")
        );
        // The made-up install holds no rig, so each is skipped with its reason.
        let table = ClassChannels::load(&install, &uses, &effects).expect("load");
        assert_eq!(
            (table.skipped.len(), table.class_set("zq")),
            (3, Some("zq.gsf"))
        );
        assert!(table.get(&flame.path, "zq.gsf").is_none());
    }

    #[test]
    fn load_reads_the_class_bars_what_swaps_put_on_them_and_what_they_reach() {
        let level = |paths: &[&'static str]| object(vec![strings_of(1, paths)]);
        let class = crate::binfab::encode_sections(&[Object {
            fields: vec![
                field(
                    7,
                    Value::Map {
                        entries: vec![(1, level(&["abilities/zq/shoot", "abilities/zq/gone"]))],
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                ),
                strings_of(11, &["abilities/zq/cast"]),
                strings_of(30, &["effects/zq/aura"]),
            ],
        }]);
        let pair = object(vec![
            string(0, "abilities/zq/shoot"),
            string(1, "abilities/zq/shoot2"),
        ]);
        let swap = prefab(vec![(
            tables::SWAP_COMPONENT,
            body(vec![base(-1.0), vec![objects_of(2, vec![pair])]]),
        )]);
        let snare = prefab(vec![(tables::STAT_EFFECT_COMPONENT, body(vec![base(1.0)]))]);
        let bullet = prefab(vec![(
            tables::PROJECTILE_COMPONENT,
            body(vec![vec![field(3, hit(10, 1.0, "effects/zq/snare"))]]),
        )]);
        let cast = item(vec![(
            SELF_CAST_USE,
            body(vec![vec![], vec![strings_of(2, &["effects/zq/snare"])]]),
        )]);
        let dir = tempfile::tempdir().expect("tempdir");
        write_install(
            dir.path(),
            &[
                ("prefabs/class/zq.binfab", class),
                (
                    "prefabs/abilities/zq/shoot.binfab",
                    item(vec![shooter("abilities/zq/bullet")]),
                ),
                (
                    "prefabs/abilities/zq/shoot2.binfab",
                    item(vec![shooter("abilities/zq/lost")]),
                ),
                ("prefabs/abilities/zq/cast.binfab", cast),
                ("prefabs/abilities/zq/bullet.binfab", bullet),
                ("prefabs/abilities/gems/zq_swap.binfab", swap),
                ("prefabs/effects/zq/aura.binfab", snare.clone()),
                ("prefabs/effects/zq/snare.binfab", snare),
                (
                    "prefabs/item/Zq_Lob.binfab",
                    item(vec![(
                        THROWER_USE,
                        body(vec![vec![], vec![string(0, "abilities/zq/bullet")]]),
                    )]),
                ),
                (
                    "prefabs/item/gem/zq_gem.binfab",
                    item(vec![
                        (0x2D2, body(vec![vec![]])),
                        (
                            ITEM_EFFECTS_USE,
                            body(vec![vec![strings_of(0, &["abilities/gems/zq_swap"])]]),
                        ),
                    ]),
                ),
            ],
        );
        let install = crate::Install::open_with(
            dir.path(),
            InstallOptions {
                cache_budget_bytes: 0,
                verify_hashes: true,
            },
        )
        .expect("open");
        let catalog = ItemCatalog::load(&install).expect("catalog");
        let (uses, effects) = AbilityUses::load(&install, &catalog, Vec::new()).expect("load");
        assert_eq!(uses.classes().collect::<Vec<_>>(), ["zq"]);
        assert_eq!(
            uses.class_abilities("zq").collect::<Vec<_>>(),
            [
                "abilities/zq/shoot",
                "abilities/zq/gone",
                "abilities/zq/cast",
                "abilities/zq/shoot2"
            ]
        );
        assert_eq!(uses.len(), 5);
        assert_eq!(uses.missing().collect::<Vec<_>>(), ["abilities/zq/gone"]);
        assert_eq!(uses.class_abilities("other").count(), 0);
        assert_eq!(
            uses.class_worn("zq").collect::<Vec<_>>(),
            ["effects/zq/aura"]
        );
        // Every ability prefab and the class's worn effect and the snare outside their directory
        // are read; the second shooter's bullet is missing.
        assert_eq!(
            effects
                .iter()
                .map(|prefab| prefab.path.as_str())
                .collect::<Vec<_>>(),
            [
                "abilities/gems/zq_swap",
                "abilities/zq/bullet",
                "abilities/zq/cast",
                "abilities/zq/shoot",
                "abilities/zq/shoot2",
                "effects/zq/aura",
                "effects/zq/snare"
            ]
        );
        assert_eq!(effects.missing().collect::<Vec<_>>(), ["abilities/zq/lost"]);
        assert!(uses.engine_ready("abilities/zq/shoot"));
        assert!(uses.engine_ready("abilities/zq/cast"));
        assert!(!uses.engine_ready("abilities/zq/shoot2"));
        assert!(uses.engine_ready("item/zq_lob"));
        // The gem is worn, its swap held.
        assert!(uses.engine_ready("item/gem/zq_gem"));
        assert_eq!(uses.engine_ready_count(), 4);
    }
}
