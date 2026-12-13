//! The one prefab reader ([`Prefab::read`]) and the table it fills ([`Prefabs`]): every ability
//! prefab, NPC ones too, what they reach, and the prefabs the world names (the roster's mobs, the
//! dungeon props, the community chest, the allies). Field numbers and the defaults of fields a
//! prefab leaves out are the component schema's (protocol/components/p1-103-457.yaml); the effects'
//! facts are docs/research/abilities-icemage.md's ("the note"), sections 2.1, 3.6 to 3.8 and 4.
//!
//! FACT, the schema: 96 component classes begin with the same 26-field section, the effect base
//! ([`EFFECT_COMPONENTS`]); a prefab holding one is an effect, and the kind's own fields are its
//! second section (0x106 has a third, the shield). CanApply refuses a `unique` effect on a holder
//! that has the prefab and an effect whose immunity tags the holder carries, and checks f3; the
//! duration is f4 seconds × f25, × f7 on a player, and a negative one never ends (the note's
//! section 3.6, `FUN_1406bbe00`, `FUN_1406bc110`).
//!
//! | Component | Fields read | Where |
//! |---|---|---|
//! | the effect base and its kinds 0x110, 0x106, 0x1E4, 0x138, 0x5C, 0x1B4, 0x11A, 0x1D2, 0x1D6, 0x226, 0x2A6, 0x236, 0x282, 0x12E, 0x20C, 0x1CE, 0x13C, 0x12C, 0x1E0, 0x2A2, 0x230, 0x2A0, 0x108, 0x2BC, 0x2BA, 0x156, 0x20A, 0x1C8, 0x2F6, 0x25E, 0x1AA, 0x276, 0x296, 0x32C, 0x322, 0x17A, 0x3E6, 0x7D8, 0x7DA, 0x240, 0x27E, 0x23E, 0x2B0, 0x2C4, 0x39A | base 3, 4, 7, 10, 11, 25 (and 16 of a 0x5C), and 6, 8, 18, and 9; each kind's s1 (0x2BA's 0 and 2, 0x1CE's but 3), the s2 of 0x13C, 0x12C, 0x1E0, 0x2A2, 0x2A6, 0x108, 0x2BC and 0x2B0 | [`Effect`], base 6, 8 and 18 [`Refreshes`], base 9 [`Prefab::apply_cooldown`] |
//! | the 0x1D4 with its 0x4E, an item's 0x1D8 | 0x4E's 0, 5, 18, 19, 25 to 27 and what [`PickupDrop::unread`] tests; 0x1D8's 0 | [`PickupDrop`], [`Prefab::pickup_effects`] |
//! | a chest's or a mob's 0x4E | 7, 8, 19 | [`LootSpec`], [`Prefab::loot`] |
//! | 0xAE and 0x22A projectile, 0xB2 explosion, 0x244 beam, 0x158 area, 0x140 at spawn, 0x146 spawner, 0x1B0 finder, 0x4A model | as their types say | [`Projectile`], [`Explosion`], [`Beam`], [`AreaEffect`], [`AtSpawn`], [`Spawner`], [`Finder`], [`Model`] |
//! | 0x2E transform, 0x142 timed removal, 0xD4 tags | 3 gravity, 4 scale; 0 seconds; 0 base tags, 1 added | [`Prefab::gravity`], [`Prefab::scale`], [`Prefab::lifetime`], [`Prefab::tags`] |
//! | 0xB0 town portal | 0 the portal's seconds | [`Prefab::town_portal`] |
//! | 0x392 objective trigger, 0x854 thread removal, 0x856 objective track (103-475) | 1 the key; s1 0 the objective ids; s1 0 the id | [`Prefab::objective`] |
//! | 0x02 health, 0x0E stats, 0x0C team | 6, 22; 0 (stat 2 the MaxHealth); 1 | [`Prefab::hittable`], [`Prefab::health`], [`Prefab::stats`], [`Prefab::team`], [`Prefab::on_mob_side`] |
//! | 0x172 lock | 12 its keys, f0 of each | [`Prefab::keys`] |
//! | 0x1DE requirements, 0x220 set removal, 0x162 cap, 0x122 text keys | 0 and 1 the conditions, 2; 0 seconds; 0, 1, 3, 6; 0 its keys | [`Requirements`], [`Prefab::sets_removal`], [`AreaCap`], [`TextKey`] |
//! | 0x2A bounds, 0x0A rigid body, 0x16 slots | 0; 4 a capsule, a box or a compound's shapes, 11 mask, 12 group; 0's count | [`Prefab::bounds`], [`RigidBody`], [`Prefab::slots`] |
//! | 0xD8 chest | s1 0 its kind | [`Prefab::chest_kind`] |
//! | 0x56 brain, 0xDE behaviour host | 19 sequences; 0 the behaviour | [`Sequence`], [`Behaviour`] |
//! | 0x19A attached | 0 the owner's bone | [`Prefab::attached`], [`Prefab::familiar_form`] |
//! | 0xBA shooter use, 0x6C melee, 0x11E brain use, 0x10E self-cast | s1; its volume; 0's class, s1 1; s1 | [`super::Shooter`], [`super::MeleeVolume`], [`Prefab::brain_use`], [`Prefab::brain_shape`], [`super::SelfCast`] |
//! | 0x164 timed state | s1 0, 4, 5, 7, 8, 11; s2 1, 2 its inline 0x108 (whose s1 follows in s2, its s2 in s3), 6 (in s4) | [`super::TimedUse`] |
//! | 0x182 reviver | s1 0 and 7, as 0x164's | [`Prefab::revive_channel`] |
//!
//! Every hit's `DamageParameters` ([`super::DAMAGE_PARAMETERS`]) is read whole; its f16 is the
//! effect each target gets, its f20 a second one. A kind not read in detail keeps its component
//! number ([`EffectDetail::Other`]), so that [`super::AbilityUses::engine_ready`] sees it; paths
//! are ASCII case folded ([`prefab_key`]), but a brain's sequences, kept as the install writes
//! them.
//!
//! The tree reader reads only the first section of an object written in a plain field, so the
//! further sections of a `polymorphicobject`'s held object land in the holder (FACT, the install:
//! an `EntityFinder`'s filter and sort, f2 and f3, read as fields of 0x1B0's section). The
//! finder's and the inline effects' readers look in both places.

use std::collections::{BTreeMap, BTreeSet};

use super::catalog::{float, objects, strings, text};
use super::melee::{MeleeShape, shape};
use super::{DAMAGE_PARAMETERS, DamageInfo, DamageParameters, HealingParameters, Modifier};
use crate::binfab::{self, Document, Object, Value};

/// The 96 component classes whose first section is the effect base (FACT, the schema: the same
/// 26 fields as 0x5C's, f0 and f1 int64 to f25 float), in wire order.
pub const EFFECT_COMPONENTS: [u64; 96] = [
    0x5A, 0x5C, 0x80, 0x106, 0x108, 0x110, 0x11A, 0x11C, 0x12C, 0x12E, 0x136, 0x138, 0x13A, 0x13C,
    0x14A, 0x156, 0x17A, 0x1AA, 0x1B4, 0x1C8, 0x1CE, 0x1D2, 0x1D4, 0x1D6, 0x1E0, 0x1E4, 0x1E6,
    0x1F4, 0x1F8, 0x20A, 0x20C, 0x226, 0x22C, 0x230, 0x232, 0x234, 0x236, 0x238, 0x23E, 0x240,
    0x25E, 0x260, 0x26A, 0x276, 0x278, 0x27E, 0x282, 0x288, 0x294, 0x296, 0x298, 0x2A0, 0x2A2,
    0x2A6, 0x2B0, 0x2BA, 0x2BC, 0x2C4, 0x2DA, 0x2EA, 0x2F6, 0x2FE, 0x300, 0x30A, 0x310, 0x318,
    0x31A, 0x322, 0x32C, 0x362, 0x37E, 0x384, 0x388, 0x38A, 0x394, 0x39A, 0x3A4, 0x3B2, 0x3B6,
    0x3C6, 0x3CA, 0x3D0, 0x3D8, 0x3E6, 0x7D8, 0x7DA, 0x7EA, 0x7F0, 0x7F2, 0x7FA, 0x80E, 0x814,
    0x81A, 0x81C, 0x834, 0x836,
];

/// The objective trigger, `{0: bool, 1: key}`: its holder's `trigger` objectives naming the key
/// move (FACT, the install: `mantra_sleep_healthregeneration` on the Mantra of Regeneration's quest
/// effect, `expertise_martialarts_08` names it).
pub const OBJECTIVE_TRIGGER_COMPONENT: u64 = 0x392;
/// The metric increment, `{0: metric, 1: amount}`, no effect base: a use's spawn adds `amount` to
/// its player's counter `metric` (FACT, the install: Warm Fuzzy Feeling's
/// `snowfest_lb_trigger_effect` adds 1 to metric 132 `EventsDailyLeaderboard`, and
/// `effects/event/soccer_2026_trigger`; ours the reading, the exe's handler was not read).
pub const METRIC_INCREMENT_COMPONENT: u64 = 0x810;
/// The thread removal (103-475, beyond the 457 registry): s1 f0 the objective ids its holder gives
/// up (FACT, the install: `welcome_back_removethread` alone).
pub const THREAD_REMOVAL_COMPONENT: u64 = 0x854;
/// The objective track (103-475): s1 f0 the objective its holder tracks (FACT, the install:
/// `welcome_back_objectivetrack` alone).
pub const OBJECTIVE_TRACK_COMPONENT: u64 = 0x856;

/// What an effect asks of its holder's objectives ([`Prefab::objective`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectiveChange {
    /// 0x392: the `trigger` objectives naming this key move.
    Trigger(String),
    /// 0x854: these held objectives are given up.
    Remove(Vec<String>),
    /// 0x856: this held objective is tracked.
    Track(String),
}

/// The stat effect (index 136; the note's sections 2.1 and 3.6: the snares).
pub const STAT_EFFECT_COMPONENT: u64 = 0x110;
/// The stat effect with a shield (index 131; the note's section 4.4: Frozen Ward).
pub const SHIELD_EFFECT_COMPONENT: u64 = 0x106;
/// The stun (index 242; FACT `FUN_14079dda0`, the note's section 4.1).
pub const STUN_COMPONENT: u64 = 0x1E4;
/// The damage over time (index 156; FACT `FUN_14066a110`, the note's section 4.3).
pub const DAMAGE_OVER_TIME_COMPONENT: u64 = 0x138;
/// The effect that applies a list of effects (index 46; the note's section 2.1).
pub const APPLY_EFFECTS_COMPONENT: u64 = 0x5C;
/// The intercept (index 218; FACT `FUN_1406e6a70`, `FUN_1406e6670`, the note's section 3.6).
pub const INTERCEPT_COMPONENT: u64 = 0x1B4;
/// The effect that spawns prefabs (index 141; the note's section 2.1).
pub const SPAWN_PREFABS_COMPONENT: u64 = 0x11A;
/// The effect that applies one of its entries by weight (index 275).
pub const RANDOM_EFFECT_COMPONENT: u64 = 0x226;
/// The random listener effect: 0x226's start with its own pick, which applies the picked
/// listener's effect once (index 339; FACT `FUN_140797620`, `FUN_140797330`):
/// [`EffectDetail::RandomListener`], the Chaos and Vanguard Vials'.
pub const RANDOM_LISTENER_COMPONENT: u64 = 0x2A6;
/// The consume listener, `InventoryEventEffectSpawner` (index 240; FACT `FUN_1406e7530`,
/// `FUN_1406e7480`, `FUN_1406e75a0`): [`UseTrigger`], every emblem's "on flask use".
pub const USE_TRIGGER_COMPONENT: u64 = 0x1E0;
/// The player-event listener (index 337; FACT `FUN_1407c91f0`, `FUN_1407c9420`, `FUN_1407c9560`):
/// [`PlayerEvent`], the Quester's and Conjurer's Vials' charge back.
pub const PLAYER_EVENT_COMPONENT: u64 = 0x2A2;
/// A 0x2DA's s1 (FACT `FUN_140696a30`, `FUN_140696820`): while held, a hit its holder deals
/// takes `chance` more critical chance (DamageParameters f28) where the holder holds `dealer`'s
/// tags and the target `target`'s, any of each, or all with `dealer_all` and `target_all`, an
/// empty list passing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CritOnTags {
    /// Field 0.
    pub chance: f32,
    /// Field 1.
    pub dealer: Vec<String>,
    /// Field 2.
    pub target: Vec<String>,
    /// Field 3.
    pub dealer_all: bool,
    /// Field 4.
    pub target_all: bool,
}

/// The forced use, a timed stat set that uses its holder's item at a slot type again and again
/// (index 280; FACT `FUN_14061ec80`, `FUN_14061eb00`):
/// [`EffectDetail::ForcedUse`], the Berserker Emblem's frenzy.
pub const FORCED_USE_COMPONENT: u64 = 0x230;
/// The damage reflect (index 336; FACT `FUN_1406ed420`, `FUN_140733eb0`):
/// [`Reflect`], the Damage Reflection Emblem's.
pub const REFLECT_COMPONENT: u64 = 0x2A0;
/// The teleport (FACT `FUN_1407a33e0`, `FUN_1407a2f30`): [`EffectDetail::Teleport`], a boss mod's.
pub const TELEPORT_EFFECT_COMPONENT: u64 = 0x14A;
/// The critical chance on tags (FACT `FUN_140696a30`, `FUN_140696820`): [`CritOnTags`].
pub const CRIT_ON_TAGS_COMPONENT: u64 = 0x2DA;
/// The effect that drops pickups, by the 0x4E beside it (index 234).
pub const DROP_COMPONENT: u64 = 0x1D4;
/// A drop's numbers, on a 0x1D4's prefab; on a mob, server-only data of its own (FACT, the schema).
pub const DROP_TABLE_COMPONENT: u64 = 0x4E;
/// What a pickup item applies to who takes it (index 236; no code of its own in the exe, FACT).
pub const PICKUP_COMPONENT: u64 = 0x1D8;
/// The effect that scales its holder while held (index 171; FACT `FUN_140736f10`, `FUN_140737100`).
pub const RESIZE_COMPONENT: u64 = 0x156;
/// The claim modifier, `ClaimModifier` (index 461; FACT `FUN_1405d4810`, `FUN_14063e540`):
/// [`EffectDetail::ClaimModifier`], the Dragon Coin Boosts'.
pub const CLAIM_MODIFIER_COMPONENT: u64 = 0x39A;
/// The loot modifier (index 458; FACT, the exe's `LootModifer` type): [`EffectDetail::LootModifier`],
/// the Drop Booster's, the Crystal Gathering Potion's and three prismatic essences'.
pub const LOOT_MODIFIER_COMPONENT: u64 = 0x394;
/// The bare effect, its base alone (index 233; the note's section 2.1: the ice mage's passive).
pub const BARE_EFFECT_COMPONENT: u64 = 0x1D2;
/// The heal (index 235; FACT `FUN_1406e5e90`).
pub const HEAL_COMPONENT: u64 = 0x1D6;
/// The ability swap (index 321; FACT, the install: the class gems' effects, the note's section 2).
pub const SWAP_COMPONENT: u64 = 0x282;
/// The slot swap (index 151; FACT, the install: it names slot types, [`EffectDetail::SlotSwap`]).
pub const SLOT_SWAP_COMPONENT: u64 = 0x12E;
/// The fuel change, a pool's add or spend at its start (index 262; FACT `FUN_1406de0e0`).
pub const FUEL_CHANGE_COMPONENT: u64 = 0x20C;
/// The renew, which restarts its holder's held effects of its list (index 228; FACT
/// `FUN_140734f40`, [`Renew`]).
pub const RENEW_COMPONENT: u64 = 0x1C8;
/// The removal, which ends some of its holder's held effects and is not held itself (index 379;
/// FACT `FUN_14069b650`; [`Remove`]).
pub const REMOVE_COMPONENT: u64 = 0x2F6;
/// The fuel tiers, effects its holder's pool of one fuel type puts on by tier (index 231; FACT
/// `FUN_1406df160`, `FUN_1406dea80`; [`FuelTiers`]).
pub const FUEL_TIERS_COMPONENT: u64 = 0x1CE;
/// The fuel upgrades a minion holds on one of its own pools (index 263; FACT `FUN_1406e0480`,
/// `FUN_1406e01a0`): not an effect ([`FuelUpgrades`]).
pub const FUEL_UPGRADES_COMPONENT: u64 = 0x20E;
/// The slow fall: while it is held, its holder's own client lets it fall no faster than |s1.f0|
/// blocks a second (index 252; FACT `FUN_140740b20`, `FUN_140775ce0`).
pub const SLOW_FALL_COMPONENT: u64 = 0x1F8;
/// What a worn picker holds (index 274; FACT `FUN_1406cc050`): an effect with
/// no effect base, one section, so not one of [`EFFECT_COMPONENTS`].
pub const EQUIPMENT_ABILITY_COMPONENT: u64 = 0x224;
/// The cooldown change (index 278; FACT `FUN_1406f7ca0`).
pub const COOLDOWN_CHANGE_COMPONENT: u64 = 0x22C;
/// The periodic self-apply (index 158; FACT `FUN_140705870`, `FUN_140705690`).
pub const PERIODIC_COMPONENT: u64 = 0x13C;
/// The combat-event trigger (index 150; FACT `FUN_140655ec0`).
pub const TRIGGER_COMPONENT: u64 = 0x12C;
/// The jump trigger, on the 0x12C's base: a jump of its holder applies its s1 (index 452; FACT
/// `FUN_140687030`, `FUN_1406c16c0`).
pub const JUMP_TRIGGER_COMPONENT: u64 = 0x388;
/// The ride trigger, on the 0x12C's base: while its holder rides as its s2 asks, its s1 is held
/// (index 45; FACT `FUN_1406fa050`, `FUN_1406f9f20`, `FUN_1406f9e70`).
pub const RIDE_TRIGGER_COMPONENT: u64 = 0x5A;
/// The block trigger: a change of the block under its holder's feet or at its body applies the
/// entries that match it (index 392; FACT ctor `0x14062bea0`, `FUN_14062c830`).
pub const BLOCK_TRIGGER_COMPONENT: u64 = 0x310;
/// The block id a 0x310 reads off the ground, and at a body out of any liquid (ours), which its
/// last ids start at (FACT `0x14062bea0`).
pub const NO_BLOCK: u16 = 0xFFFF;
/// The periodic spawner, which applies its effect to what its finder picks (index 132; FACT
/// `FUN_1405fc500`).
pub const PULSE_COMPONENT: u64 = 0x108;
/// The pull, which moves its holder toward the entity its 0x0C f0 names, or down, on the
/// holder's own client, the authority's for a mob (index 287; FACT `FUN_1406f3e80`,
/// `FUN_1406f3910`).
pub const PULL_COMPONENT: u64 = 0x23E;
/// The damage modifier, a listener on its holder's hits (index 261; FACT `FUN_1406f89d0`,
/// `FUN_1406f88b0`).
pub const DAMAGE_MODIFIER_COMPONENT: u64 = 0x20A;
/// The shaped hit: at its start, on the server alone, its finder's targets take its hit once each
/// (index 383; FACT `FUN_140668e50`, `FUN_140668ac0`).
pub const SHAPED_HIT_COMPONENT: u64 = 0x2FE;
/// The spawner that applies its effect to its holder once, at its start (FACT `FUN_140703910`;
/// the inline `onetimeeffectspawner`, by its layout, INFERRED).
const ONE_TIME_COMPONENT: u64 = 0x236;
/// The slot cooldown, one-shot at its start (index 401; FACT `FUN_14079c9f0`, `FUN_14079c840`):
/// [`SlotCooldown`].
pub const SLOT_COOLDOWN_COMPONENT: u64 = 0x322;
/// The immunity: while held, no hit takes anything of its holder (index 189; FACT
/// `FUN_1406e7e20`, `FUN_1406e7e70`, `FUN_1408bfb90`):
/// [`EffectDetail::Immunity`].
pub const IMMUNITY_COMPONENT: u64 = 0x17A;
/// The stat transmutation: while held, the stats of the item its holder wears at a slot type
/// count as other stats (FACT ctor `0x1407b47a0`, `FUN_1407b4a10`): [`Transmute`].
pub const TRANSMUTE_COMPONENT: u64 = 0x3E6;
/// The energy set (index 1004; FACT `FUN_1405df1a0`, `FUN_1405df250`):
/// [`SetEnergy`].
pub const ENERGY_SET_COMPONENT: u64 = 0x7D8;
/// The aura (FACT `FUN_140600970`, `FUN_140600b60`, `FUN_140600ae0`):
/// [`Aura`].
pub const AURA_COMPONENT: u64 = 0x240;
/// The energy VFX (FACT `FUN_1405d72b0`, `FUN_1405d7500`): the client draws
/// its tiers from the energy it is told, and the authority runs its s1.f0 alone.
pub const ENERGY_VFX_COMPONENT: u64 = 0x7DA;
/// The grapple's attach, written inline as [`GRAPPLE_ATTACHED_EFFECT`] (FACT ctor `0x1406e0900`,
/// `FUN_1406e0bc0`, `FUN_1406e0e30`): [`EffectDetail::GrappleAttach`].
pub const GRAPPLE_ATTACH_COMPONENT: u64 = 0x27E;
/// The cooldown watcher (index 344; FACT ctor `0x14065d590`):
/// [`EffectDetail::CooldownWatch`].
pub const COOLDOWN_WATCH_COMPONENT: u64 = 0x2B0;
/// The death-save block (index 354; FACT ctor `0x14066f630`):
/// [`EffectDetail::SaveBlock`].
pub const SAVE_BLOCK_COMPONENT: u64 = 0x2C4;
/// The slot use, `TriggerInteractableEffect` (index 282; FACT `FUN_1407b5340` → `FUN_1407430e0`):
/// [`EffectDetail::UseSlot`], the Death-Defying Vial's automatic drink.
pub const USE_SLOT_COMPONENT: u64 = 0x234;
/// The no-ride (index 384; FACT `FUN_14066f9b0`, `FUN_14066fa30`): while
/// held, its player rides and glides on nothing; its s1 f0, the authority's, says whether it rode
/// at its start. Read as [`EffectDetail::Other`].
pub const NO_RIDE_COMPONENT: u64 = 0x300;
/// The inline class of [`GRAPPLE_ATTACH_COMPONENT`] (OBSERVED 4 of 4 attaches: told as it).
pub const GRAPPLE_ATTACHED_EFFECT: &str = "grappleattachedeffect";
/// The removal time a 0x5C's child sets on its holder (index 272; FACT `FUN_1406ed7f0`): one
/// field, no effect base, so not one of [`EFFECT_COMPONENTS`].
pub const SET_REMOVAL_COMPONENT: u64 = 0x220;
/// The cap on how many of a kind stand near each other (index 177; FACT `FUN_1406f4960`).
pub const AREA_CAP_COMPONENT: u64 = 0x162;
/// The pulses of a standing shape's hits (index 290, the exe's `beamdamage`; FACT `FUN_140611760`,
/// `FUN_1406110b0`).
pub const BEAM_COMPONENT: u64 = 0x244;
/// The area that applies an effect to the hostiles in its shape (index 172; FACT `FUN_1406e4fd0`,
/// `FUN_1406e4ec0`, `FUN_1406e4e10`): one section, no effect base.
pub const AREA_EFFECT_COMPONENT: u64 = 0x158;
/// The scale by health (index 350; FACT `FUN_14072cfe0`).
pub const SCALE_COMPONENT: u64 = 0x2BC;
/// The played animation (index 349; FACT `FUN_1405fba90`): it removes itself at its start.
pub const ANIMATION_COMPONENT: u64 = 0x2BA;
/// The hide of a slot type (FACT `FUN_1406cf2d0`, xreads X5), held as an effect.
pub const SLOT_HIDE_COMPONENT: u64 = 0x298;
/// The polymorph (index 213; FACT `FUN_14072afc0`): [`Polymorph`].
pub const POLYMORPH_COMPONENT: u64 = 0x1AA;
/// The drain (index 303; FACT `FUN_140674200`): [`Drain`].
pub const DRAIN_COMPONENT: u64 = 0x25E;
/// The tier manager (index 447; FACT exe.md §3.2 `FUN_1407ca680`): [`TierManager`].
pub const TIER_MANAGER_COMPONENT: u64 = 0x37E;
/// The hit override (index 315; FACT `FUN_140734b00`, `FUN_1406f51d0`):
/// [`HitOverride`].
pub const HIT_OVERRIDE_COMPONENT: u64 = 0x276;
/// The taunt (index 331; FACT `FUN_1407a2840`, `FUN_1407a2780`, `FUN_1407a2ba0`):
/// [`Taunt`].
pub const TAUNT_COMPONENT: u64 = 0x296;
/// The damage share (index 406; FACT `FUN_14069abc0`, `FUN_14069ae20`):
/// [`Redirect`].
pub const REDIRECT_COMPONENT: u64 = 0x32C;
/// The absorb (index 304; FACT `FUN_1405f2e20`, `FUN_1405f2f70`):
/// [`Absorb`].
pub const ABSORB_COMPONENT: u64 = 0x260;
/// The leech (index 281; FACT `FUN_1406ecab0`, `FUN_1406eceb0`):
/// [`Leech`].
pub const LEECH_COMPONENT: u64 = 0x232;
/// The effect entity's own component (index 130), empty: an effect whose prefab holds it and
/// whose base f22 is set its player may end ([`Prefab::removable`]; FACT `FUN_1406bd780`).
pub const REMOVABLE_COMPONENT: u64 = 0x104;
/// The fuel pools a player, or a minion whose prefab holds it, keeps (index 230; FACT
/// `FUN_1406db9a0`, `FUN_1406dc030`): not an effect.
pub const FUEL_POOLS_COMPONENT: u64 = 0x1CC;
/// The same hide for its holder's life, beside what else its holder is (FACT `FUN_1406cee90`, X5;
/// [`HolderHide`]): not one of [`EFFECT_COMPONENTS`], and run on a 0x5C that is not held alone,
/// which lives for no time, and on an ability entity.
pub const HOLDER_HIDE_COMPONENT: u64 = 0x216;
/// The 0x2BA mode that asks its holder's animation graph for its node (FACT `FUN_1405fab00`).
pub const GRAPH_MODE: i64 = 1;
/// The 0x2BA mode that plays its animation by name on its holder, which the client does (FACT
/// `FUN_1405fab80`, no role check): the jubilant song's dance.
pub const NAMED_MODE: i64 = 0;
/// The effects a creature's text keys apply (index 145; FACT `FUN_1405f38c0`).
pub const TEXT_KEYS_COMPONENT: u64 = 0x122;
/// The text keys a player wears (s1 f0, as [`TEXT_KEYS_COMPONENT`]'s s0 f0; FACT `FUN_1405f3800`).
pub const PLAYER_KEYS_COMPONENT: u64 = 0x278;
/// How a brain uses an ability of its sequences (index 143): a `polymorphicobject` (FACT, the
/// schema) whose class names it (`Shoot`, `Throw`, `AreaPhysics`, `finder`, `NoTarget` in the
/// install, on NPC abilities alone; what each decides UNKNOWN).
pub const BRAIN_USE_COMPONENT: u64 = 0x11E;
/// The transform; field 3 is its gravity (INFERRED: −24 on the ice mage's icicle, 0 on its
/// bullets, the default −10 elsewhere; the note's section 4.2).
pub const TRANSFORM_COMPONENT: u64 = 0x2E;
/// The timed removal (index 161; FACT `FUN_1406ed5f0`, the note's section 4.2).
pub const TIMED_REMOVAL_COMPONENT: u64 = 0x142;

/// The town portal component, `TownPortal` (index 88; FACT, its names `townportal` and `TownPortal`
/// in its vtable `0x14113afd0`): on the authority, the entity that holds it opens a portal to the
/// world's starting point where it stands, for f0 seconds, and goes (FACT `FUN_140793790`: the
/// portal registered with the world's 0xAC service, owner, owner's name, position and f0, then the
/// holder destroyed); the Origin Portal Potion's `townportal_spawn` holds it.
pub const TOWN_PORTAL_COMPONENT: u64 = 0xB0;
/// The effects applied at spawn (index 160; FACT `FUN_1406be050`, the note's section 4.2).
pub const AT_SPAWN_COMPONENT: u64 = 0x140;
/// The prefab spawner (index 163; FACT `FUN_140784670`: a projectile's impact, the note's section
/// 3.7).
pub const SPAWNER_COMPONENT: u64 = 0x146;
/// The entity finder (index 216; FACT `FUN_1406c6ce0` → `FUN_1406c6350`, the note's section 4.3).
pub const FINDER_COMPONENT: u64 = 0x1B0;
/// The blueprint model (index 37).
pub const MODEL_COMPONENT: u64 = 0x4A;
/// The hit gate (index 475; [`EffectDetail::Gate`]).
pub const HIT_GATE_COMPONENT: u64 = 0x3B6;
/// The sign text, `{0: [title keys], 1: [content keys], 2: int}` ([`Prefab::sign`]).
pub const SIGN_COMPONENT: u64 = 0xCE;
/// The particle effect, `{0: path, …, 8: scale}` ([`Prefab::particle`]).
pub const PARTICLE_COMPONENT: u64 = 0x2C;
/// The tags (index 106; FACT `FUN_1407a2390`).
pub const TAGS_COMPONENT: u64 = 0xD4;

/// A prefab path as the tables key it: relative to `prefabs/`, without `.binfab` or `.prefab`,
/// ASCII case folded, trimmed (a key of a key is the same key: the install holds one file whose
/// name ends in a space before its extension).
#[must_use]
pub fn prefab_key(path: &str) -> String {
    let path = path.trim().to_ascii_lowercase();
    let path = path.strip_prefix("prefabs/").unwrap_or(&path);
    let path = path
        .strip_suffix(".binfab")
        .or_else(|| path.strip_suffix(".prefab"))
        .unwrap_or(path);
    path.trim_end().to_owned()
}

/// Whether `path` is its own [`prefab_key`]: trimmed, lowercase, with no `prefabs/` folder and
/// no file ending.
fn is_key(path: &str) -> bool {
    path.trim() == path
        && !path.bytes().any(|byte| byte.is_ascii_uppercase())
        && !path.starts_with("prefabs/")
        && !path.ends_with(".binfab")
        && !path.ends_with(".prefab")
}

/// The prefabs read ([`Prefab::read`], module docs), by [`prefab_key`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prefabs {
    by_path: BTreeMap<String, Prefab>,
    /// Paths a chain names that the install does not hold.
    missing: BTreeSet<String>,
    /// Paths a chain names whose files do not parse as entity prefabs.
    unreadable: BTreeSet<String>,
    /// The keys its 0x278s name, ASCII case folded.
    player_keys: BTreeSet<String>,
}

impl Prefabs {
    /// A table of these prefabs, for tests and fixtures; the first of a path is kept.
    pub fn from_prefabs(prefabs: impl IntoIterator<Item = Prefab>) -> Self {
        let mut by_path = BTreeMap::new();
        for prefab in prefabs {
            by_path.entry(prefab.path.clone()).or_insert(prefab);
        }
        Self {
            by_path,
            ..Self::default()
        }
        .keyed()
    }

    /// This table with its [`Prefabs::player_keys`] read.
    fn keyed(mut self) -> Self {
        let details = self
            .by_path
            .values()
            .filter_map(|p| Some(&p.effect.as_ref()?.detail));
        let keys = details.filter_map(|detail| match detail {
            EffectDetail::Keys(keys) => Some(keys.iter().map(|on| on.key.to_ascii_lowercase())),
            _ => None,
        });
        self.player_keys = keys.flatten().collect();
        self
    }

    /// Whether a 0x278 of the table names the animation text key `text` (ASCII case ignored): a
    /// player's swing plans those keys whatever it wears at its begin, the key's moment judging
    /// what it applies.
    #[must_use]
    pub fn names_player_key(&self, text: &str) -> bool {
        self.player_keys.contains(&text.to_ascii_lowercase())
    }

    /// The table with `paths` as named by a chain but not in the install, for tests.
    #[must_use]
    pub fn with_missing<'a>(mut self, paths: impl IntoIterator<Item = &'a str>) -> Self {
        self.missing.extend(paths.into_iter().map(prefab_key));
        self
    }

    /// The table with `paths` as named by a chain but not parsing as entity prefabs, for tests.
    #[must_use]
    pub fn with_unreadable<'a>(mut self, paths: impl IntoIterator<Item = &'a str>) -> Self {
        self.unreadable.extend(paths.into_iter().map(prefab_key));
        self
    }

    /// The prefab at `path` ([`prefab_key`] is applied), or the inline effect `{holder}#{index}`:
    /// a 0x140's ([`InlineEffect::prefab`]), then its 0x164's ([`super::TimedUse::held`]).
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&Prefab> {
        // A path that is its own key already, as the content and the mobs keep theirs, is read
        // with no copy (the hot paths ask for those every tick).
        if is_key(path) && !path.contains(INLINE_MARK) {
            return self.by_path.get(path);
        }
        let key = prefab_key(path);
        let Some((holder, index)) = key.split_once(INLINE_MARK) else {
            return self.by_path.get(&key);
        };
        let holder = self.by_path.get(holder)?;
        let inline = holder.at_spawn.iter().flat_map(|at_spawn| &at_spawn.inline);
        let timed = holder
            .timed
            .as_deref()
            .into_iter()
            .map(|timed| timed.held.as_deref());
        let mut held = inline.map(|inline| inline.prefab.as_deref()).chain(timed);
        held.nth(index.parse::<usize>().ok()?).flatten()
    }

    /// The prefab at `path` ([`prefab_key`] is applied), for a data file's change at load
    /// (`libretrv_world::conveyance_forms`).
    pub fn get_mut(&mut self, path: &str) -> Option<&mut Prefab> {
        self.by_path.get_mut(&prefab_key(path))
    }

    /// What the turret minion `creature` uses when it throws its own: its
    /// first sequence's first ability, a brain's 0x72 whose `Throw` names no spawner
    /// ([`Prefab::throws`]); `None` for a mob, any other brain or use.
    #[must_use]
    pub fn turret_throw(&self, creature: &Prefab) -> Option<&Prefab> {
        let turret = |brain: &&Behaviour| creature.is_minion() && brain.is("turret");
        creature.behaviour.as_ref().filter(turret)?;
        let used = self.get(creature.sequences.first()?.abilities.first()?)?;
        (used.thrower.is_some() && used.throws.as_deref() == Some("")).then_some(used)
    }

    /// Whether a chain names `path` and the install does not hold it.
    #[must_use]
    pub fn is_missing(&self, path: &str) -> bool {
        self.missing.contains(&prefab_key(path))
    }

    /// The paths a chain names that the install does not hold, in path order.
    pub fn missing(&self) -> impl Iterator<Item = &str> {
        self.missing.iter().map(String::as_str)
    }

    /// The paths a chain names whose files do not parse as entity prefabs, in path order. What
    /// they would reach is not known, so an ability that reaches one is not engine-ready.
    pub fn unreadable(&self) -> impl Iterator<Item = &str> {
        self.unreadable.iter().map(String::as_str)
    }

    /// Every prefab, in path order.
    pub fn iter(&self) -> impl Iterator<Item = &Prefab> {
        self.by_path.values()
    }

    /// How many prefabs it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_path.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
    }

    /// The prefabs reached from `start` breadth first through [`Prefab::reaches`], not past a mob
    /// of its own ([`NPC_ZONE`]) or a prefab never applied ([`Prefab::out_of_scope`]); the paths
    /// that do not parse ([`Prefabs::unreadable`]) and those the table lacks.
    #[must_use]
    pub fn reach<'a>(&'a self, start: impl IntoIterator<Item = &'a str>) -> Reach<'a> {
        self.reach_by(start, false, false)
    }

    /// [`Prefabs::reach`] of a mob's chain, which stops at a creature an [`NPC_RANKED`] impact
    /// bears too.
    #[must_use]
    pub fn reach_mob<'a>(&'a self, start: impl IntoIterator<Item = &'a str>) -> Reach<'a> {
        self.reach_by(start, true, false)
    }

    /// [`Prefabs::reach_mob`] for a `mob`'s chain, else [`Prefabs::reach`]; `judged`, a readiness
    /// walk's, stops at a 0x2A6's entries, which its draw judges each apart
    /// ([`Prefab::drawn_apart`]).
    pub(super) fn reach_by<'a>(
        &'a self,
        start: impl IntoIterator<Item = &'a str>,
        mob: bool,
        judged: bool,
    ) -> Reach<'a> {
        let mut reach = Reach::default();
        let mut seen = BTreeSet::new();
        let mut zoned = BTreeSet::new();
        let mut queue: std::collections::VecDeque<String> =
            start.into_iter().map(prefab_key).collect();
        while let Some(path) = queue.pop_front() {
            if path.is_empty() || !seen.insert(path.clone()) {
                continue;
            }
            match self.get(&path) {
                Some(prefab) if prefab.kind == CREATURE && zoned.contains(&path) => {
                    reach.borne.push(prefab);
                }
                Some(prefab) if prefab.out_of_scope() => reach.cut.push(prefab),
                Some(prefab) => {
                    if let Some(EffectDetail::Spawn(spawn)) =
                        prefab.effect.as_ref().map(|e| &e.detail)
                        && spawn.spawn_type == NPC_ZONE
                    {
                        zoned.extend(spawn.prefabs.iter().cloned());
                    }
                    let ranked = |s: &&Spawner| mob && s.spawn_type == NPC_RANKED;
                    let impact = (prefab.spawner.as_deref().into_iter())
                        .filter(|s| s.spawn_type == NPC_ZONE || ranked(s));
                    zoned.extend(impact.map(|s| s.prefab.clone()));
                    let apart = if judged { prefab.drawn_apart() } else { &[] };
                    let next = prefab.reaches().into_iter().map(prefab_key);
                    queue.extend(next.filter(|path| apart.iter().all(|(entry, _)| entry != path)));
                    reach.prefabs.push(prefab);
                }
                None if self.unreadable.contains(&path) => reach.unreadable.push(path),
                None => reach.absent.push(path),
            }
        }
        reach
    }

    /// Reads the prefabs reached from `start` breadth first through [`Prefab::reaches`],
    /// each from `fetch`. A path the install lacks is noted as missing, one whose file does not
    /// parse as an entity as unreadable ([`Prefabs::unreadable`]); neither reaches further.
    ///
    /// # Errors
    ///
    /// The first error of `fetch`.
    pub(super) fn load(
        start: impl IntoIterator<Item = String>,
        mut fetch: impl FnMut(&str) -> Result<Fetched, crate::Error>,
    ) -> Result<Self, crate::Error> {
        let mut table = Self::default();
        let mut queue: std::collections::VecDeque<String> =
            start.into_iter().map(|path| prefab_key(&path)).collect();
        let mut seen = BTreeSet::new();
        while let Some(path) = queue.pop_front() {
            if path.is_empty() || !seen.insert(path.clone()) {
                continue;
            }
            match fetch(&path)? {
                Fetched::Prefab(prefab) => {
                    queue.extend(prefab.reaches().into_iter().map(prefab_key));
                    table.by_path.insert(path, *prefab);
                }
                Fetched::Unreadable => {
                    table.unreadable.insert(path);
                }
                Fetched::Missing => {
                    table.missing.insert(path);
                }
            }
        }
        Ok(table.keyed())
    }
}

/// What [`Prefabs::load`]'s source gives for one path.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Fetched {
    /// The prefab, read (boxed: a prefab is large beside the other two).
    Prefab(Box<Prefab>),
    /// A file that does not parse as an entity prefab.
    Unreadable,
    /// No file: the install does not hold it.
    Missing,
}

impl Fetched {
    /// What the file `data` (`None` for no file) at `path` gives.
    pub(super) fn of(path: &str, data: Option<&[u8]>) -> Self {
        match data.map(|data| Prefab::read(path, data)) {
            Some(Some(prefab)) => Self::Prefab(Box::new(prefab)),
            Some(None) => Self::Unreadable,
            None => Self::Missing,
        }
    }
}

/// What [`Prefabs::reach`] found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reach<'a> {
    /// The prefabs reached, breadth first.
    pub prefabs: Vec<&'a Prefab>,
    /// The creatures it stops at, mobs of their own ([`Prefabs::reach`]).
    pub borne: Vec<&'a Prefab>,
    /// The prefabs it stops at, never applied ([`Prefab::out_of_scope`]).
    pub cut: Vec<&'a Prefab>,
    /// The paths reached whose files do not parse as entity prefabs.
    pub unreadable: Vec<String>,
    /// The other paths reached that the table has not.
    pub absent: Vec<String>,
}

/// A prefab's rig ([`Prefab::rig`]): what a polymorph's f16 copies of it ([`Polymorph::copying`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrefabRig {
    /// 0x50 f0: its skeleton, under `models/`.
    pub skeleton: String,
    /// 0x52 f0: its animation set, under `models/`.
    pub set: String,
    /// 0x50 f1: its parts, in key order.
    pub parts: Vec<super::SkinPart>,
    /// 0xB8 f0: its footsteps' kind.
    pub footsteps: Option<i64>,
}

/// The sounds 0xB8 f7 (`FootstepSounds`) names for a body's steps, jumps and landings: the client
/// plays `Play_<name>_walk` or `_run` at a step, `Play_<name>_jump` and `_jumpland`, each read when
/// it happens, and its footsteps' kind's generic sounds where a name is empty (FACT
/// `FUN_140276670`, `FUN_1402752a0`, `FUN_140275c30`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepSounds {
    /// f3: the jump's.
    pub jump: String,
    /// f4: the landing's.
    pub land: String,
    /// f5: the steps'.
    pub steps: String,
}

impl StepSounds {
    fn read(object: &Object<'_>) -> Box<Self> {
        Box::new(Self {
            jump: text(object, 3),
            land: text(object, 4),
            steps: text(object, 5),
        })
    }
}

/// One prefab: an effect, an ability entity, a mob, a prop, or several of them (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prefab {
    /// Its path ([`prefab_key`]).
    pub path: String,
    /// Its entity kind (0x58 a creature, 0x4E an object, 0x36 an item).
    pub kind: u8,
    /// Its components, in file order.
    pub components: Vec<u64>,
    /// 0xD4: its base tags (f0), then its added tags (f1).
    pub tags: Vec<String>,
    /// Its effect component, the first of [`EFFECT_COMPONENTS`] it has.
    pub effect: Option<Effect>,
    /// That effect's base's [`Refreshes`].
    pub refreshes: Refreshes,
    /// That effect's base's f9: for how many seconds an add of it refuses the next on its holder
    /// (FACT CanApply `FUN_1406bffa0` reads the path's cooldown; INFERRED that the add starts it).
    pub apply_cooldown: f32,
    /// Every `DamageParameters` it holds ([`DAMAGE_PARAMETERS`], in that list's order), with the
    /// component and field each sits in.
    pub hits: Vec<(u64, u64, DamageParameters)>,
    /// 0x1F4 in its `Destroyer` mode.
    pub converter: Option<Box<super::BlockConverter>>,
    /// 0x3A4's own section; what it reaches is its [`Prefab::finder`].
    pub gardening: Option<super::Gardening>,
    /// 0x1A0, a thrown sponge's pick-up (boxed, few prefabs hold one).
    pub sponge: Option<Box<super::Sponge>>,
    /// 0xAE.
    pub projectile: Option<Box<Projectile>>,
    /// 0x2E f3, when it has the transform (default −10).
    pub gravity: Option<f32>,
    /// 0x2E f4, when it has the transform (default 1): the scale it is drawn at.
    pub scale: Option<f32>,
    /// 0xB2.
    pub explosion: Option<Box<Explosion>>,
    /// 0x244.
    pub beam: Option<Box<Beam>>,
    /// 0x158.
    pub area_effect: Option<AreaEffect>,
    /// 0x142 f0: the seconds after which it removes itself (default −1, never).
    pub lifetime: Option<f64>,
    /// 0xB0 f0: the seconds the town portal it opens stands ([`TOWN_PORTAL_COMPONENT`]; default
    /// 90).
    pub town_portal: Option<f64>,
    /// 0x134, on an ability entity that is a portal itself (a bottle world's; boxed, few prefabs
    /// hold one).
    pub portal: Option<Box<super::OpenPortal>>,
    /// What it asks of its holder's objectives: 0x392's trigger, 0x854's removal or 0x856's track
    /// ([`ObjectiveChange`]; boxed, few prefabs hold one).
    pub objective: Option<Box<ObjectiveChange>>,
    /// 0x810: the player counter it adds to and by how much ([`METRIC_INCREMENT_COMPONENT`]; boxed,
    /// few prefabs hold one).
    pub metric_increment: Option<Box<(i64, i64)>>,
    /// 0x220 f0: the seconds after which it has its holder removed (default −1, never).
    pub sets_removal: Option<f64>,
    /// 0x1DE, which an effect's CanApply checks of its holder.
    pub requirements: Option<Requirements>,
    /// 0x1DE: each condition's failure text (its f1's f0, a key such as the Downfeather's
    /// `$prefabs_item_consumable_meta_800_use_requirement`), in the order of
    /// [`Requirements::conditions`], empty where it names none; a 0x31C use refused by them names
    /// those of the conditions that fail (FACT `FUN_140735250`).
    pub requirement_texts: Vec<String>,
    /// 0x162.
    pub area_cap: Option<AreaCap>,
    /// 0x122 f0.
    pub text_keys: Vec<TextKey>,
    /// 0x140.
    pub at_spawn: Option<AtSpawn>,
    /// 0x146: what it spawns; on a projectile, its impact entity, spawned where it hits or lands
    /// (FACT `FUN_140784670`, on the authority only; the note's sections 3.7 and 4.2).
    pub spawner: Option<Box<Spawner>>,
    /// 0x1B0.
    pub finder: Option<Box<Finder>>,
    /// 0x4A.
    pub model: Option<Model>,
    /// 0xCE: its sign's title and content keys, f0 and f1 (FACT, the install: the delve
    /// deltaliths' `$prefabs_placeable_deco_delve_<x>_interactable_sign_title`).
    pub sign: Option<Box<(Vec<String>, Vec<String>)>>,
    /// 0x2C: its particle effect, f0, at the scale f8 (FACT, the install: a deltalith's).
    pub particle: Option<Box<(String, f32)>>,
    /// 0x02 f22: its health (default −1, which the client takes for dead).
    pub health: Option<f64>,
    /// 0x02 f6 (default false): hostile hits can hit it, so a player's minion of it is the mobs'
    /// (INFERRED: 1 on the phoenix and the decoy, 0 on the plants; in
    /// the exe a hit's knockback moves its holder, FACT `FUN_1408bfb90`, `FUN_1408c1170`).
    pub hittable: bool,
    /// 0x02 f15, f24 and f25: what a hit takes of it.
    pub clamp: Option<HitClamp>,
    /// 0x210 f0 to f3: whether its owner keeps it.
    pub owner_check: Option<OwnerCheck>,
    /// 0x216.
    pub holder_hide: Option<HolderHide>,
    /// A creature's 0x0 s1 f1 is `WorldHealth` (4): the world's health bar may show it once its
    /// id is in the 0x2CE list (FACT `FUN_14077ca60`, `FUN_1407c99a0`).
    pub world_health: bool,
    /// 0x0E f0: its stats by stat type, stat 2 its MaxHealth ([`Prefab::max_health`]).
    pub stats: Option<Vec<f32>>,
    /// A 0x4E that names no item (f0 0, f5 empty): it drops nothing (INFERRED).
    pub empty_table: bool,
    /// Its 0x4E's gear rule, a chest's or a mob's.
    pub loot: Option<LootSpec>,
    /// Its 0x4E's f11, the share of a kill's experience it gives (default 1.0; the delves' XP
    /// share, plan D0b); `None` without a 0x4E.
    pub xp_share: Option<f32>,
    /// Its delve device components as it sets them ([`super::DelveDefaults`]); `None` without one
    /// (boxed, few prefabs hold one).
    pub delve: Option<Box<super::DelveDefaults>>,
    /// 0x0C f1: its team (default 0).
    pub team: Option<i64>,
    /// 0x2A f0: its collision box, width, height and depth.
    pub bounds: Option<[f32; 3]>,
    /// 0x0A.
    pub rigid_body: Option<RigidBody>,
    /// 0x56 f19: its brain's ability sequences.
    pub sequences: Vec<Sequence>,
    /// 0x270 f0: its phases, by index, each the f0 of its `Phase`: its ways on, which the update
    /// tests in order each tick (FACT `FUN_140727600`); the `Phase`'s f1 and f2 are what the
    /// client shows of it (FACT `FUN_140727380`, `FUN_140144e40`). `None` without 0x270.
    pub phases: Option<Vec<Vec<PhaseWay>>>,
    /// 0x56 f3 (default 5): its brain's action time in seconds, times its stat 24
    /// (`ActionTimeMod`; FACT `FUN_14077a410`).
    pub action_time: Option<f32>,
    /// 0x20E.
    pub upgrades: Option<FuelUpgrades>,
    /// 0x56 f6 (default 11): a melee brain picks a target within this + 10 blocks (FACT
    /// `FUN_14061de30`).
    pub search: Option<f32>,
    /// 0x56 f12 (default 0.3): its brain's speed share in mode 1, `idlewander`'s (FACT
    /// `FUN_14061ca00`, `FUN_14077af10`).
    pub idle_pace: Option<f32>,
    /// 0x56 f13 (default 0.4): its brain's speed share in modes 3 and 4, a back-off's negated
    /// (FACT `FUN_14077af10`, `FUN_140613240`).
    pub back_pace: Option<f32>,
    /// 0x56 f21: its brain's speed share when it runs from a player, a `skittish`'s `escape`
    /// (OBSERVED gap-1-9 §5: the escape update carries it as `npcmovement`); `None` where the
    /// brain leaves it out.
    pub run_pace: Option<f32>,
    /// 0x56 f16: its brain pushes it away from the brained creatures near it (FACT
    /// `FUN_14077b610`).
    pub crowds: bool,
    /// 0x56 f22 (default true): its brain takes a target only where it can walk to it (FACT
    /// `FUN_140779bb0`).
    pub walks_to: bool,
    /// 0x56 f23: without f22, only one it sees within its f6.
    pub sees_to: bool,
    /// 0x56 f4: its brain's name key, empty where it holds none.
    pub name: Option<String>,
    /// 0x50 and 0x52: its rig and animation set, with its footsteps; boxed, as most prefabs hold
    /// none.
    pub rig: Option<Box<PrefabRig>>,
    /// 0xB8 f7: the sounds its steps, jumps and landings make, where it names any.
    pub step_sounds: Option<Box<StepSounds>>,
    /// 0x19A f0: the owner's bone the client puts it on every frame (FACT `FUN_1406d3080`).
    pub attached: Option<String>,
    /// 0x1B2 f0: its parts that come off as its health falls, with their rig pieces.
    pub parts: Vec<super::PartEntry>,
    /// How many pieces its rig 0x50 f1 holds.
    pub pieces: usize,
    /// 0xDE f0.
    pub behaviour: Option<Behaviour>,
    /// 0x16 f0: how many slots it holds, a mob's ability slots or a chest's.
    pub slots: Option<usize>,
    /// 0xD8 f0: the kind of chest it is, 0 a community chest, 1 a club's, 2 a club's officers'
    /// (FACT, the install's three chest interactives; the window's branch `FUN_14026c0c0`).
    pub chest_kind: Option<i64>,
    /// 0xBA s1: its use, a shooter's.
    pub shooter: Option<Box<super::Shooter>>,
    /// 0x11E f0's class: how a brain uses it ([`BRAIN_USE_COMPONENT`]).
    pub brain_use: Option<String>,
    /// 0x11E s1: an `AreaPhysics` use's shape, which must find the brain's target (ours; FACT
    /// `FUN_140702120` runs it as a finder, INFERRED as the server's pick).
    pub brain_shape: Option<BrainShape>,
    /// A `Throw` use's own f1: the spawner whose `ThrowTarget` lob must reach the brain's target
    /// (FACT `FUN_140702450`); empty where its f0 is 0 or its f1 empty (the user's own thrower),
    /// which the engine does not run.
    pub throws: Option<String>,
    /// 0x10E s1: its use, a self-cast's.
    pub self_cast: Option<Box<super::SelfCast>>,
    /// 0x6C: the volume its melee hit covers.
    pub melee: Option<super::MeleeVolume>,
    /// 0x6C: what it does beside that, as a brain's ability.
    pub swing: Option<Box<super::BrainSwing>>,
    /// 0x164: its timed state, a brain's use.
    pub timed: Option<Box<super::TimedUse>>,
    /// 0x182: seconds from its revive's begin to its end, which raises its target, as a timed
    /// use's ([`super::TimedUse::lasts`]).
    pub revive_channel: Option<f64>,
    /// 0x184 s1: its channel, a brain's use.
    pub channel: Option<Box<super::ChannelUse>>,
    /// 0x78 s1: its leap, a brain's use.
    pub leap: Option<Box<super::LeapUse>>,
    /// 0x72 s1: its throw, a brain's use.
    pub thrower: Option<Box<super::BrainThrow>>,
    /// 0x246 s1: its spawn pattern, a brain's use.
    pub pattern: Option<Box<super::SpawnPattern>>,
    /// A `finder` use's own EntityFinder (f1, its filter and sort beside it), which must find
    /// someone about the brain (FACT `FUN_140701640`: the class's finder at +0x70).
    pub gate_finder: Option<Box<Finder>>,
    /// 0x1D8 f0: on a pickup item, what it applies to who takes it.
    pub pickup_effects: Vec<String>,
    /// 0x172 f12: the items its lock takes, each key's f0.
    pub keys: Vec<String>,
    /// Every `abilities/` path its file names anywhere, folded, in file order: a byte harvest,
    /// which finds what an ability's use spawns or applies too ([`super::BlockAttacks::of`]).
    pub names: Vec<String>,
    /// 0x12A s0: the effects its wearer holds while it is equipped (f0) and whether the wearer
    /// casts them (f1; FACT `FUN_1406cf620`), the Geode battery's among them; boxed, as few prefabs
    /// hold one. [`Prefab::reaches`] does not follow it.
    pub item_effects: Option<Box<super::ItemEffects>>,
}

/// The requirements 0x1DE (FACT `FUN_1407354b0`): conditions tested against an actor, all of
/// which must hold (INFERRED: `setany` and `setnone` are classes of their own, [`Condition`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Requirements {
    /// Fields 0 and 1: its conditions.
    pub conditions: Vec<Condition>,
    /// Field 2: tested against the actor's controlling entity instead.
    pub of_controller: bool,
}

impl Requirements {
    pub(crate) fn read(object: &Object<'_>) -> Self {
        let conditions = [0, 1]
            .into_iter()
            .flat_map(|number| object.items(number).unwrap_or_default())
            .map(Condition::held)
            .collect();
        Self {
            conditions,
            of_controller: boolean(object, 2, false),
        }
    }

    /// Each condition's failure text, its f1's f0, in the order [`Requirements::read`] reads
    /// them ([`Prefab::requirement_texts`]).
    pub(crate) fn failure_texts(object: &Object<'_>) -> Vec<String> {
        let failure = |item: &Value<'_>| {
            let first = item.as_sections().and_then(<[_]>::first);
            let text_of = first.and_then(|first| first.get(1)?.as_object());
            text_of.map(|failure| text(failure, 0)).unwrap_or_default()
        };
        let items = [0, 1].into_iter();
        let items = items.flat_map(|number| object.items(number).unwrap_or_default());
        items.map(failure).collect()
    }
}

/// The cap 0x162 (FACT `FUN_1406f4960`): at its entity's birth, while
/// `count` (raised by its f4 tags its owner holds) or more others that match stand within
/// `radius`, the oldest goes; f2 has no reader.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaCap {
    /// Field 0: the cap.
    pub count: i64,
    /// Field 1: the radius, in blocks.
    pub radius: f32,
    /// Field 3: only those of the same owner match.
    pub same_owner: bool,
    /// Field 6: those holding this tag match; empty, those of the same prefab.
    pub tag: String,
    /// Field 4's `ModifierTag`s, each `{f0 tag, f1 int}`: the int is added to the cap while the
    /// owner holds the tag (FACT; the flask minions' `flaskEffectMultiminion`,
    /// which the Vial of Minion Multiplication's worn effect holds).
    pub raised: Vec<(String, i64)>,
}

/// One condition: a `polymorphicobject` whose f0 names its class and whose own fields follow its
/// f1, the held object's first section (module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    /// `PowerRank`: the actor's power rank against f0 and f1 by the mode f2, 0 at least f0, 1 at
    /// most f1, 2 between them (FACT `FUN_1408592a0`).
    PowerRank {
        /// Field 0.
        low: i64,
        /// Field 1.
        high: i64,
        /// Field 2.
        mode: i64,
    },
    /// `Tags`: the actor holds every tag of f0 (INFERRED: all, from the install's pairs of a
    /// weekday's tag and its event's).
    Tags(Vec<String>),
    /// `healthPercent`: the actor's health over its most against f0 and f1 by the mode f2, as
    /// [`Condition::PowerRank`]'s (FACT `FUN_140858730`).
    HealthPercent {
        /// Field 0.
        low: f32,
        /// Field 1.
        high: f32,
        /// Field 2.
        mode: i64,
    },
    /// `phase`: the actor's 0x270 phase is f0; never on one without phases (FACT `FUN_1408591c0`).
    Phase(i64),
    /// `none`: it always holds (INFERRED: the lasher bulb's empty brain sequence).
    Always,
    /// `setnone`: none of f0's conditions holds (INFERRED from its name and the Spit Fire nova's
    /// "not on cooldown" gate, as trvd reads an item's `setnone` requirement,
    /// `libretrv_world::requirements`). Read when all of them are
    /// ([`Condition::is_read`]); one over a class not read never holds (ours).
    SetNone(Vec<Condition>),
    /// `setall`: every one of f0's conditions holds, none holding too (FACT `FUN_14083ad50`). Read
    /// when all of them are; one over a class not read never holds (ours).
    SetAll(Vec<Condition>),
    /// `setany`: one of f0's conditions holds, none of an empty one (INFERRED from its name and
    /// the finders' `SetAny`, FACT `0x1406c2b80`; milk's player effect's gate). Read when all of
    /// them are.
    SetAny(Vec<Condition>),
    /// `ZoneTag`: f0 is empty, or the zone at the actor carries one of its tags (FACT
    /// `FUN_14083e5a0`).
    ZoneTag(Vec<String>),
    /// `ZoneLevel`: the level of the zone at the actor against f0 and f1 by the mode f2, as
    /// [`Condition::PowerRank`]'s; never outside a zone (INFERRED from its name and the
    /// Sundered Uplands' glide reduction tiers, 0 to 10, 11 to 13 and 14 to 100: OBSERVED aw, the
    /// low one in a level-10 world and the middle one in a level-13 world).
    ZoneLevel {
        /// Field 0.
        low: i64,
        /// Field 1.
        high: i64,
        /// Field 2.
        mode: i64,
    },
    /// `WorldType`: the world's type is among f0's when it lists any, and not among f1's (FACT
    /// `FUN_14083d470`).
    WorldType {
        /// Field 0.
        only: Vec<i64>,
        /// Field 1.
        never: Vec<i64>,
    },
    /// `fuel`: the actor's pool of the type f0, truncated to an integer, against f1 and f2 by the
    /// mode f3, as [`Condition::PowerRank`]'s; never on an actor without pools (FACT
    /// `FUN_140857ef0`).
    Fuel {
        /// Field 0.
        kind: i64,
        /// Field 1.
        low: f32,
        /// Field 2.
        high: f32,
        /// Field 3.
        mode: i64,
    },
    /// `EnergyPercent`: the actor's whole energy over its whole stat 3 against f0 and f1 by the
    /// mode f2, as [`Condition::PowerRank`]'s; never on an actor without energy (FACT
    /// `FUN_140857c50`, `FUN_1408c0f70`).
    EnergyPercent {
        /// Field 0.
        low: f32,
        /// Field 1.
        high: f32,
        /// Field 2.
        mode: i64,
    },
    /// `quickslotmode`: the actor's quick-slot mode is f0, or one of f0's when it is a list (FACT
    /// `FUN_140857720`; the install's two give one whole number).
    QuickSlotMode(Vec<i64>),
    /// `ActiveClass`: the actor's active class, the client's number of it, is one of f0's (FACT
    /// forms, the gearcraft leaves: knight 0 to solarion 17, as the recipe form's
    /// `activeclass`).
    ActiveClass(Vec<i64>),
    /// `Profession`: the actor's level in the profession f0, the tiers it reached, against the
    /// floats f1 and f2 by the mode f3, as [`Condition::PowerRank`]'s (FACT forms, the vault
    /// choosers' `Profession(6, n, n, 2)`, f1 and f2 32-bit floats, 1.0 Novice to 5.0 Star
    /// Catcher; INFERRED the level, as the recipe form's `profession`).
    Profession {
        /// Field 0, a [`super::profession`] value.
        profession: i64,
        /// Field 1.
        low: f32,
        /// Field 2.
        high: f32,
        /// Field 3.
        mode: i64,
    },
    /// `subclasspowerrank`: the power rank of the actor's subclass, the class its active class has
    /// as subclass, against f0 and f1 by the mode f2, as [`Condition::PowerRank`]'s; never without
    /// a subclass (FACT `FUN_140859800`, the subclass passives' tier gates).
    SubclassPowerRank {
        /// Field 0.
        low: i64,
        /// Field 1.
        high: i64,
        /// Field 2.
        mode: i64,
    },
    /// `subclasslevel`: the level of the actor's subclass, as [`Condition::SubclassPowerRank`]
    /// reads its power rank (FACT `FUN_140859750`; the Fae Trickster's mount tiers).
    SubclassLevel {
        /// Field 0.
        low: i64,
        /// Field 1.
        high: i64,
        /// Field 2.
        mode: i64,
    },
    /// Any other class, not read: it never holds (ours).
    Other(String),
}

impl Condition {
    fn read(object: &Object<'_>) -> Self {
        let class = text(object, 0);
        let own = own_fields(object);
        let band = |own: &Object<'_>| {
            let at = |field| whole(own, field).unwrap_or(0);
            (at(0), at(1), at(2))
        };
        if class.eq_ignore_ascii_case("PowerRank") {
            let (low, high, mode) = band(&own);
            Self::PowerRank { low, high, mode }
        } else if class.eq_ignore_ascii_case("subclasspowerrank") {
            let (low, high, mode) = band(&own);
            Self::SubclassPowerRank { low, high, mode }
        } else if class.eq_ignore_ascii_case("subclasslevel") {
            let (low, high, mode) = band(&own);
            Self::SubclassLevel { low, high, mode }
        } else if class.eq_ignore_ascii_case("ZoneLevel") {
            let (low, high, mode) = band(&own);
            Self::ZoneLevel { low, high, mode }
        } else if class.eq_ignore_ascii_case("Tags") {
            Self::Tags(strings(&own, 0))
        } else if class.eq_ignore_ascii_case("healthPercent") {
            Self::HealthPercent {
                low: float(&own, 0).unwrap_or(0.0),
                high: float(&own, 1).unwrap_or(0.0),
                mode: whole(&own, 2).unwrap_or(0),
            }
        } else if class.eq_ignore_ascii_case("phase") {
            Self::Phase(whole(&own, 0).unwrap_or(0))
        } else if class.eq_ignore_ascii_case("none") {
            Self::Always
        } else if class.eq_ignore_ascii_case("setnone") {
            let inner = own.items(0).unwrap_or_default();
            Self::SetNone(inner.iter().map(Self::held).collect())
        } else if class.eq_ignore_ascii_case("setall") {
            let inner = own.items(0).unwrap_or_default();
            Self::SetAll(inner.iter().map(Self::held).collect())
        } else if class.eq_ignore_ascii_case("setany") {
            let inner = own.items(0).unwrap_or_default();
            Self::SetAny(inner.iter().map(Self::held).collect())
        } else if class.eq_ignore_ascii_case("ZoneTag") {
            Self::ZoneTag(strings(&own, 0))
        } else if class.eq_ignore_ascii_case("WorldType") {
            Self::WorldType {
                only: wholes(&own, 0),
                never: wholes(&own, 1),
            }
        } else if class.eq_ignore_ascii_case("fuel") {
            Self::Fuel {
                kind: whole(&own, 0).unwrap_or(0),
                low: float(&own, 1).unwrap_or(0.0),
                high: float(&own, 2).unwrap_or(0.0),
                mode: whole(&own, 3).unwrap_or(0),
            }
        } else if class.eq_ignore_ascii_case("EnergyPercent") {
            Self::EnergyPercent {
                low: float(&own, 0).unwrap_or(0.0),
                high: float(&own, 1).unwrap_or(0.0),
                mode: whole(&own, 2).unwrap_or(0),
            }
        } else if class.eq_ignore_ascii_case("quickslotmode") {
            // A single mode on the install, a list in the exe's reading.
            let modes = own.items(0).map_or_else(
                || whole(&own, 0).into_iter().collect(),
                |items| items.iter().filter_map(whole_value).collect(),
            );
            Self::QuickSlotMode(modes)
        } else if class.eq_ignore_ascii_case("ActiveClass") {
            Self::ActiveClass(wholes(&own, 0))
        } else if class.eq_ignore_ascii_case("Profession") {
            Self::Profession {
                profession: whole(&own, 0).unwrap_or(-1),
                low: float(&own, 1).unwrap_or(0.0),
                high: float(&own, 2).unwrap_or(0.0),
                mode: whole(&own, 3).unwrap_or(0),
            }
        } else {
            Self::Other(class)
        }
    }

    /// The condition a list holds as `item`, a `polymorphicobject`'s sections.
    fn held(item: &Value<'_>) -> Self {
        let first = item.as_sections().and_then(<[_]>::first);
        first.map_or(Self::Other(String::new()), Self::read)
    }

    /// Whether it reads whole: not an [`Condition::Other`], a power rank, health or energy share or
    /// fuel of a mode outside 0 to 2, nor a set over one.
    #[must_use]
    pub fn is_read(&self) -> bool {
        match self {
            Self::Other(_) => false,
            Self::PowerRank { mode, .. }
            | Self::SubclassPowerRank { mode, .. }
            | Self::SubclassLevel { mode, .. }
            | Self::ZoneLevel { mode, .. }
            | Self::HealthPercent { mode, .. }
            | Self::EnergyPercent { mode, .. }
            | Self::Fuel { mode, .. }
            | Self::Profession { mode, .. } => (0..=2).contains(mode),
            Self::SetNone(inner) | Self::SetAll(inner) | Self::SetAny(inner) => {
                inner.iter().all(Self::is_read)
            }
            Self::Tags(_)
            | Self::Phase(_)
            | Self::Always
            | Self::ZoneTag(_)
            | Self::QuickSlotMode(_)
            | Self::ActiveClass(_)
            | Self::WorldType { .. } => true,
        }
    }
}

/// The own fields of a `polymorphicobject`: those after its f1, the held object's first section.
fn own_fields<'a>(object: &Object<'a>) -> Object<'a> {
    Object {
        fields: object
            .fields
            .iter()
            .skip_while(|field| field.number != 1)
            .skip(1)
            .cloned()
            .collect(),
    }
}

/// The rigid body 0x0A, each field at the schema's default when left out.
#[derive(Debug, Clone, PartialEq)]
pub struct RigidBody {
    /// Field 11 (default 209): the groups it collides with.
    pub mask: i64,
    /// Field 12 (default 8): its collision group.
    pub group: i64,
    /// Field 4's f3, its whole size along x, y and z (INFERRED, as a melee box's; the prefab's 0x2A
    /// bounds equal it in every box-bodied chest, FACT the install), when that shape is a box (kind
    /// 2, an AABB, FACT `KShapeType`); `None` for any other kind.
    pub aabb: Option<[f32; 3]>,
    /// Field 4, its shape, when that is a capsule (kind 3); `None` for any other kind.
    pub capsule: Option<BodyCapsule>,
    /// Field 4's attached shapes (f6), when that is a compound (kind 6); empty for any other kind.
    pub parts: Vec<BodyPart>,
}

/// A compound body's shape, a `KAttachedShape` (f0 its `KShape`, f1 its bone, f2 its offset), as
/// `FUN_1407f1e40` and `FUN_1407f24d0` build it (FACT): kind 1 a sphere of radius f1, kinds 3 and
/// 4 a capsule of radius f1 along its bone's y or z (Bullet's `CapsuleZ`), its f2 from tip to tip,
/// a box (kind 2) the ball within its f3 (ours), any other kind a sphere of 0.5. Nothing scales its
/// radius or its core.
#[derive(Debug, Clone, PartialEq)]
pub struct BodyPart {
    /// f1: the bone it stands at (FACT `FUN_1408c7fb0`).
    pub bone: String,
    /// f2: where it stands from the bone, in the model's frame, which the bone's turn leaves alone.
    pub offset: [f32; 3],
    /// Its radius.
    pub radius: f32,
    /// Its core between its caps' centres, |f2 − 2r| (FACT for f2 above 2r; INFERRED below, as a
    /// single capsule's); 0 for a sphere.
    pub core: f32,
    /// The axis of its bone it lies along.
    pub axis: [f32; 3],
}

/// A rigid body's capsule, built by `FUN_1407f2ec0` → `FUN_1409100b0` from its `KShape` of kind 3
/// (FACT, the note's section 3.7). That builder takes f2 from tip to tip, where a melee shape's
/// takes it between the caps' centres ([`MeleeShape::Upright`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyCapsule {
    /// Field 1.
    pub radius: f32,
    /// Field 2, from tip to tip.
    pub height: f32,
}

/// One ability sequence of a brain, 0x56 f19 (`AbilitySequence`, FACT `FUN_140779b00`): the
/// install's boss prefabs hold several, the other mobs one, the basic melee attack.
#[derive(Debug, Clone, PartialEq)]
pub struct Sequence {
    /// Field 0: its abilities, below `prefabs/`, as the install writes them.
    pub abilities: Vec<String>,
    /// Field 2 (default 1).
    pub weight: u32,
    /// Field 4: what must hold for it to be used (the gatling's `Tags` of its full spawner).
    pub condition: Option<Condition>,
}

/// An `AreaPhysics` brain use's shape, 0x11E s1 (FACT, the finder base's slots 11 to 13,
/// `FUN_1406c6fb0`, `FUN_1406c7050`, `FUN_1406c70e0`): it stands at its bone, posed, its offset
/// in the bone's frame, and turns with the bone.
#[derive(Debug, Clone, PartialEq)]
pub struct BrainShape {
    /// Field 1.
    pub shape: MeleeShape,
    /// Field 2: the bone; `None` at the holder.
    pub bone: Option<String>,
    /// Field 5: its offset from the bone, in the bone's frame.
    pub offset: [f32; 3],
}

/// One way on from a creature's phase ([`Prefab::phases`]): a `polymorphicobject` whose f1's f0
/// is the phase it leads to and whose own f0 says when (FACT `FUN_14080b3b0`, `FUN_14080b380`).
#[derive(Debug, Clone, PartialEq)]
pub struct PhaseWay {
    /// The phase it leads to.
    pub next: i64,
    /// When it holds.
    pub rule: PhaseRule,
}

/// When a [`PhaseWay`] holds.
#[derive(Debug, Clone, PartialEq)]
pub enum PhaseRule {
    /// `requirement`: its condition holds on the holder (FACT `LAB_14080a910`).
    Requirement(Condition),
    /// `interaction`: the holder's use of this ability ended (INFERRED: its byte +0xC8, bound to
    /// the holder's 0x6A, FACT `FUN_14080be80`).
    Interaction(String),
    /// Any other class, not read: it never holds (ours).
    Other(String),
}

impl PhaseWay {
    fn read(object: &Object<'_>) -> Self {
        let class = text(object, 0);
        let base = object.get(1).and_then(Value::as_object);
        let own = own_fields(object);
        let rule = if class.eq_ignore_ascii_case("requirement") {
            let condition = own.get(0).and_then(Value::as_object);
            PhaseRule::Requirement(
                condition.map_or(Condition::Other(String::new()), Condition::read),
            )
        } else if class.eq_ignore_ascii_case("interaction") {
            PhaseRule::Interaction(text(&own, 0))
        } else {
            PhaseRule::Other(class)
        };
        Self {
            next: base.and_then(|base| whole(base, 0)).unwrap_or(0),
            rule,
        }
    }
}

/// A brain's behaviour, 0xDE f0: a `polymorphicobject` whose f0 names its class (`meleeBasic`,
/// `shooterBasic`, `throwerBasic`, `immobile`) and whose f1 holds its numbers, read by field
/// number, each at the definition's constructor value when left out (FACT `FUN_14074d8f0`,
/// `FUN_14074de50`; docs/research/s8-mob-attacks.md sections 8.1 and 8.2).
#[derive(Debug, Clone, PartialEq)]
pub struct Behaviour {
    /// Its class.
    pub class: String,
    /// Field 0 (default 0): the attack state's near distance; a `shooterBasic` or a
    /// `throwerBasic` may back away from a target nearer.
    pub near: f32,
    /// Field 1 (default 2): the attack state's reach, a `shooterBasic`'s range, the distance a
    /// `throwerBasic` or a `minionShooter` holds within; a `turret`'s search reach (INFERRED).
    pub reach: f32,
    /// Field 2 (default 5): a `shooterBasic`'s give-up, in seconds; a `meleeBasic`'s and a
    /// `minionMelee`'s time between its picks (FACT `FUN_14061de30`), a `turret`'s (INFERRED).
    pub give_up: f64,
    /// Field 3 (default 0.2): a `shooterBasic`'s or a `throwerBasic`'s chance to back away.
    pub back_away: f32,
    /// Field 5 (default 1): a `minionMelee`'s or a `minionShooter`'s follow distance, its state
    /// 5's (FACT `FUN_14074de50`, `FUN_14074eb30`, `FUN_14074ed20`).
    pub follow: f32,
    /// Field 2 when written as a 32-bit float, which `give_up` (an f64) does not read: a cave
    /// critter's `wanderer` writes it so (`libretrv_world::geode::behaviours`).
    pub wide: Option<f32>,
}

impl Behaviour {
    /// The ranged brain whose attack state is `throwattack` (FACT `FUN_14074f380`): it holds
    /// within its f1 of a target and backs off from one nearer than f0 by its f3's chance (FACT
    /// `FUN_14061afc0`, `FUN_14061b2b0`).
    pub const THROWER: &str = "throwerBasic";

    /// The walking minion brain that follows its owner as a `minionMelee` and shoots: its state
    /// map is `minionMelee`'s line for line but for state 2, a `shootattack` (node type 7, as
    /// `shooterBasic`'s) that also takes f3, the back-away chance (FACT `FUN_14074ed20` against
    /// `FUN_14074eb30`). The Tomb Raiser's pet3 holds one.
    pub const MINION_SHOOTER: &str = "minionShooter";

    /// The constructor's numbers, of no class.
    pub const DEFAULT: Self = Self {
        class: String::new(),
        near: 0.0,
        reach: 2.0,
        give_up: 5.0,
        back_away: 0.2,
        follow: 1.0,
        wide: None,
    };

    /// Whether its class is `class`, ASCII case ignored.
    #[must_use]
    pub fn is(&self, class: &str) -> bool {
        self.class.eq_ignore_ascii_case(class)
    }

    /// Whether it walks: a chicken's `meleeBasic`, a phoenix's `minionMelee` (FACT `FUN_14074daf0`,
    /// `FUN_14074eb30`), a flask's floating eye's [`Behaviour::THROWER`], a mob's brain on a
    /// player's minion, or a [`Behaviour::MINION_SHOOTER`].
    #[must_use]
    pub fn walks(&self) -> bool {
        self.is("meleeBasic") || self.follows_owner() || self.is(Self::THROWER)
    }

    /// Whether it follows its owner past its f5 with no foe and never gives up by time: a
    /// `minionMelee` or a [`Behaviour::MINION_SHOOTER`], whose maps hold a state 5 follow and no
    /// `return` (FACT `FUN_14074eb30`, `FUN_14074ed20`).
    #[must_use]
    pub fn follows_owner(&self) -> bool {
        self.is("minionMelee") || self.is(Self::MINION_SHOOTER)
    }

    /// Whether it holds within its f1 of a target and shoots there, with no near distance: a
    /// [`Behaviour::THROWER`] (FACT `FUN_14061afc0`) or a [`Behaviour::MINION_SHOOTER`], whose
    /// `shootattack` goes back to chasing past f1 (FACT `FUN_14074ed20`, `FUN_14061e670`). Both
    /// brains' back-away chance f3 is left out (ours).
    #[must_use]
    pub fn holds_at_reach(&self) -> bool {
        self.is(Self::THROWER) || self.is(Self::MINION_SHOOTER)
    }

    fn read(definition: &Object<'_>) -> Self {
        let empty = Object::default();
        let numbers = definition
            .get(1)
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let default = Self::DEFAULT;
        Self {
            class: text(definition, 0),
            near: float(numbers, 0).unwrap_or(default.near),
            reach: float(numbers, 1).unwrap_or(default.reach),
            give_up: double(numbers, 2).unwrap_or(default.give_up),
            back_away: float(numbers, 3).unwrap_or(default.back_away),
            follow: float(numbers, 5).unwrap_or(default.follow),
            wide: float(numbers, 2),
        }
    }
}

impl Prefab {
    /// Reads the entity prefab `data` at `path`; `None` when it is not an entity.
    #[must_use]
    pub fn read(path: &str, data: &[u8]) -> Option<Self> {
        let entity = binfab::parse_entity(data).ok()?;
        let doc = |kind: u64| entity.component(kind).map(binfab::parse_sections);
        let first_of = |kind: u64| doc(kind).map(|doc| first(&doc));
        let effect_kind = (entity.components.iter().map(|(kind, _)| *kind))
            .find(|kind| EFFECT_COMPONENTS.contains(kind));
        let effect = effect_kind
            .and_then(|kind| doc(kind).map(|doc| Effect::read(kind, &doc)))
            .map(|effect| effect.with_drop(first_of(DROP_TABLE_COMPONENT).as_ref()))
            .or_else(|| {
                first_of(EQUIPMENT_ABILITY_COMPONENT).map(|s0| Effect::equipment_ability(&s0))
            });
        let tags = first_of(TAGS_COMPONENT)
            .map(|tags| [strings(&tags, 0), strings(&tags, 1)].concat())
            .unwrap_or_default();
        let brain_use = first_of(BRAIN_USE_COMPONENT)
            .and_then(|object| object.get(0)?.as_object().map(|class| text(class, 0)));
        let throws = first_of(BRAIN_USE_COMPONENT).and_then(|object| {
            let class = object.get(0)?.as_object()?;
            let own = own_fields(class);
            let given = boolean(&own, 0, true);
            let spawner = own.str(1).filter(|_| given).map(prefab_key);
            let throws = text(class, 0).eq_ignore_ascii_case("Throw");
            throws.then(|| spawner.unwrap_or_default())
        });
        let gate_finder = first_of(BRAIN_USE_COMPONENT).and_then(|object| {
            let class = object.get(0)?.as_object()?;
            let own = own_fields(class);
            let finder = own.get(1)?.as_object()?;
            let finds = text(class, 0).eq_ignore_ascii_case("finder");
            finds.then(|| Box::new(Finder::of(finder, &own)))
        });
        let floats = |object: &Object<'_>, number| -> Vec<f32> {
            let items = object.items(number).unwrap_or_default();
            items.iter().filter_map(Value::as_f32).collect()
        };
        let mut names: Vec<String> = binfab::harvest_strings(data, 4)
            .into_iter()
            .map(|found| found.text.to_ascii_lowercase())
            .filter(|text| text.starts_with("abilities/"))
            .collect();
        names.dedup();
        let at_spawn = first_of(AT_SPAWN_COMPONENT).map(|object| AtSpawn::read(&object, path));
        let (entries, pieces) = super::parts::read(
            first_of(super::parts::PARTS_COMPONENT).as_ref(),
            first_of(RIG).as_ref(),
        );
        // A 0x164's held effect comes after the 0x140's inline ones (`Prefabs::get`).
        let inlines = at_spawn.as_ref().map_or(0, |at| at.inline.len());
        let held = format!("{}{INLINE_MARK}{inlines}", prefab_key(path));
        Some(Self {
            path: prefab_key(path),
            kind: entity.kind,
            components: entity.components.iter().map(|(kind, _)| *kind).collect(),
            tags,
            effect,
            refreshes: (effect_kind.and_then(first_of).as_ref())
                .map_or_else(Refreshes::default, Refreshes::read),
            apply_cooldown: (effect_kind.and_then(first_of).as_ref())
                .and_then(|base| float(base, 9))
                .unwrap_or(0.0),
            hits: hits_of(&entity),
            converter: doc(super::BLOCK_CONVERTER)
                .as_ref()
                .and_then(super::converter::read)
                .map(Box::new),
            gardening: doc(super::GARDENING_COMPONENT)
                .and_then(|doc| Some(super::Gardening::read(doc.sections.get(1)?))),
            sponge: first_of(super::SPONGE_COMPONENT)
                .map(|own| Box::new(super::Sponge::read(&own))),
            projectile: first_of(PROJECTILE)
                .map(|object| Projectile::read(&object))
                .or_else(|| doc(RETURNER).map(|doc| Projectile::returning(&doc)))
                .map(Box::new),
            gravity: first_of(TRANSFORM_COMPONENT)
                .map(|object| float(&object, 3).unwrap_or(DEFAULT_GRAVITY)),
            scale: first_of(TRANSFORM_COMPONENT).map(|object| float(&object, 4).unwrap_or(1.0)),
            explosion: first_of(EXPLOSION).map(|object| Box::new(Explosion::read(&object))),
            beam: first_of(BEAM_COMPONENT).map(|object| Box::new(Beam::read(&object))),
            area_effect: first_of(AREA_EFFECT_COMPONENT).map(|object| AreaEffect {
                effect: object.str(0).map(prefab_key).unwrap_or_default(),
                by_holder: boolean(&object, 1, true),
                period: float(&object, 2).unwrap_or(1.0),
                delay: float(&object, 3).unwrap_or(0.0),
                shape: object.get(4).and_then(Value::as_object).and_then(shape),
            }),
            lifetime: first_of(TIMED_REMOVAL_COMPONENT)
                .map(|object| double(&object, 0).unwrap_or(-1.0)),
            town_portal: first_of(TOWN_PORTAL_COMPONENT)
                .map(|object| double(&object, 0).unwrap_or(90.0)),
            portal: super::OpenPortal::of(&entity).map(Box::new),
            metric_increment: first_of(METRIC_INCREMENT_COMPONENT).map(|object| {
                Box::new((
                    whole(&object, 0).unwrap_or(0),
                    whole(&object, 1).unwrap_or(0),
                ))
            }),
            objective: first_of(OBJECTIVE_TRIGGER_COMPONENT)
                .map(|object| ObjectiveChange::Trigger(text(&object, 1)))
                .or_else(|| {
                    let doc = doc(THREAD_REMOVAL_COMPONENT)?;
                    Some(ObjectiveChange::Remove(strings(doc.sections.get(1)?, 0)))
                })
                .or_else(|| {
                    let doc = doc(OBJECTIVE_TRACK_COMPONENT)?;
                    Some(ObjectiveChange::Track(text(doc.sections.get(1)?, 0)))
                })
                .map(Box::new),
            sets_removal: first_of(SET_REMOVAL_COMPONENT)
                .map(|object| double(&object, 0).unwrap_or(-1.0)),
            requirements: first_of(super::REQUIREMENTS_COMPONENT)
                .map(|object| Requirements::read(&object)),
            requirement_texts: first_of(super::REQUIREMENTS_COMPONENT)
                .map(|object| Requirements::failure_texts(&object))
                .unwrap_or_default(),
            area_cap: first_of(AREA_CAP_COMPONENT).map(|object| AreaCap {
                count: whole(&object, 0).unwrap_or(0),
                radius: float(&object, 1).unwrap_or(0.0),
                same_owner: boolean(&object, 3, false),
                tag: text(&object, 6),
                raised: objects(&object, 4)
                    .map(|raise| (text(raise, 0), whole(raise, 1).unwrap_or(0)))
                    .collect(),
            }),
            text_keys: first_of(TEXT_KEYS_COMPONENT)
                .map(|object| TextKey::read_list(&object))
                .unwrap_or_default(),
            at_spawn,
            spawner: first_of(SPAWNER_COMPONENT).map(|object| Box::new(Spawner::read(&object))),
            finder: first_of(FINDER_COMPONENT).map(|object| Box::new(Finder::read(&object))),
            model: first_of(MODEL_COMPONENT).map(|object| Model::read(&object)),
            sign: first_of(SIGN_COMPONENT)
                .map(|object| Box::new((strings(&object, 0), strings(&object, 1)))),
            particle: first_of(PARTICLE_COMPONENT)
                .map(|object| Box::new((text(&object, 0), float(&object, 8).unwrap_or(1.0)))),
            health: first_of(HEALTH).map(|object| double(&object, 22).unwrap_or(-1.0)),
            hittable: first_of(HEALTH).is_some_and(|object| boolean(&object, 6, false)),
            clamp: first_of(HEALTH).map(|object| HitClamp {
                share: float(&object, 15).unwrap_or(-1.0),
                most: whole(&object, 24).unwrap_or(-1),
                least: whole(&object, 25).unwrap_or(0),
            }),
            owner_check: first_of(OWNER_CHECK).map(|object| OwnerCheck {
                range: float(&object, 0).unwrap_or(0.0),
                class: boolean(&object, 1, false).then(|| whole(&object, 2).unwrap_or(-1)),
                with_owner: boolean(&object, 3, false),
            }),
            holder_hide: first_of(HOLDER_HIDE_COMPONENT).map(|object| HolderHide::read(&object)),
            world_health: entity.kind == CREATURE
                && doc(OWN).and_then(|doc| whole(doc.sections.get(1)?, 1)) == Some(WORLD_HEALTH),
            stats: first_of(STATS).map(|object| floats(&object, 0)),
            empty_table: first_of(DROP_TABLE_COMPONENT).is_some_and(|object| {
                whole(&object, 0) == Some(0) && object.str(5).is_none_or(str::is_empty)
            }),
            loot: first_of(DROP_TABLE_COMPONENT).map(|object| LootSpec::read(&object)),
            xp_share: first_of(DROP_TABLE_COMPONENT)
                .map(|object| float(&object, 11).unwrap_or(1.0)),
            delve: super::DelveDefaults::read(&entity).map(Box::new),
            team: first_of(TEAM).map(|object| whole(&object, 1).unwrap_or(0)),
            bounds: first_of(BOUNDS).and_then(|object| floats(&object, 0).try_into().ok()),
            rigid_body: first_of(RIGID_BODY).map(|object| RigidBody {
                mask: whole(&object, 11).unwrap_or(209),
                group: whole(&object, 12).unwrap_or(8),
                aabb: object.get(4).and_then(Value::as_object).and_then(aabb),
                capsule: object.get(4).and_then(Value::as_object).and_then(capsule),
                parts: object
                    .get(4)
                    .and_then(Value::as_object)
                    .map_or_else(Vec::new, parts),
            }),
            sequences: first_of(BRAIN)
                .map(|object| sequences(&object))
                .unwrap_or_default(),
            phases: first_of(PHASES).map(|object| phases(&object)),
            action_time: first_of(BRAIN).map(|object| float(&object, 3).unwrap_or(5.0)),
            upgrades: first_of(FUEL_UPGRADES_COMPONENT).map(|object| FuelUpgrades::read(&object)),
            search: first_of(BRAIN).map(|object| float(&object, 6).unwrap_or(BRAIN_SEARCH)),
            idle_pace: first_of(BRAIN).map(|object| float(&object, 12).unwrap_or(0.3)),
            back_pace: first_of(BRAIN).map(|object| float(&object, 13).unwrap_or(0.4)),
            run_pace: first_of(BRAIN).and_then(|object| float(&object, 21)),
            crowds: first_of(BRAIN).is_some_and(|object| boolean(&object, 16, false)),
            walks_to: first_of(BRAIN).is_some_and(|object| boolean(&object, 22, true)),
            sees_to: first_of(BRAIN).is_some_and(|object| boolean(&object, 23, false)),
            name: first_of(BRAIN).map(|object| text(&object, 4)),
            rig: first_of(RIG)
                .zip(first_of(ANIMATION_SET))
                .map(|(rig, set)| {
                    Box::new(PrefabRig {
                        skeleton: text(&rig, 0),
                        set: text(&set, 0),
                        parts: super::look::rig_parts(&rig),
                        footsteps: first_of(FOOTSTEPS_COMPONENT)
                            .and_then(|object| whole(&object, 0)),
                    })
                }),
            step_sounds: first_of(FOOTSTEPS_COMPONENT)
                .and_then(|object| object.get(7)?.as_object().map(StepSounds::read))
                .filter(|sounds| **sounds != StepSounds::default()),
            attached: first_of(ATTACHED_COMPONENT).map(|object| text(&object, 0)),
            parts: entries,
            pieces,
            behaviour: first_of(BEHAVIOUR_HOST)
                .and_then(|object| object.get(0)?.as_object().map(Behaviour::read)),
            slots: first_of(ABILITY_SLOTS).map(|object| object.items(0).map_or(0, <[_]>::len)),
            chest_kind: doc(CHEST_COMPONENT).map(|doc| {
                let own = doc.sections.get(1).cloned().unwrap_or_default();
                whole(&own, 0).unwrap_or(0)
            }),
            shooter: doc(super::SHOOTER_USE).map(|doc| {
                let own = doc.sections.get(1).cloned().unwrap_or_default();
                Box::new(super::Shooter::read(&own))
            }),
            brain_shape: brain_use
                .as_deref()
                .filter(|class| class.eq_ignore_ascii_case("AreaPhysics"))
                .and(doc(BRAIN_USE_COMPONENT))
                .and_then(|doc| {
                    let section = doc.sections.get(1)?;
                    Some(BrainShape {
                        shape: shape(section.get(1)?.as_object()?)?,
                        bone: Some(text(section, 2)).filter(|bone| !bone.is_empty()),
                        offset: floats(section, 5).try_into().unwrap_or_default(),
                    })
                }),
            brain_use,
            throws,
            self_cast: doc(super::SELF_CAST_USE)
                .and_then(|doc| Some(Box::new(super::SelfCast::read(doc.sections.get(1)?)))),
            melee: super::melee::volume_of(&entity),
            swing: super::melee::swing_of(&entity).map(Box::new),
            timed: (doc(super::TIMED_USE))
                .map(|doc| Box::new(super::TimedUse::read(&doc.sections, &held))),
            revive_channel: (doc(super::REVIVER_USE))
                .map(|doc| super::TimedUse::read(&doc.sections, "").lasts()),
            channel: doc(super::CHANNEL_USE)
                .and_then(|doc| Some(Box::new(super::ChannelUse::read(doc.sections.get(1)?)))),
            leap: doc(super::DASH_COMPONENT)
                .and_then(|doc| Some(Box::new(super::LeapUse::read(doc.sections.get(1)?)))),
            thrower: (doc(super::THROWER_USE).or_else(|| doc(super::NET_USE)))
                .and_then(|doc| Some(Box::new(super::BrainThrow::read(doc.sections.get(1)?)))),
            pattern: doc(super::PATTERN_USE)
                .and_then(|doc| Some(Box::new(super::SpawnPattern::read(doc.sections.get(1)?)))),
            gate_finder,
            pickup_effects: first_of(PICKUP_COMPONENT)
                .map(|object| paths(&object, 0))
                .unwrap_or_default(),
            keys: first_of(LOCK)
                .map(|lock| {
                    objects(&lock, 12)
                        .map(|key| prefab_key(&text(key, 0)))
                        .collect()
                })
                .unwrap_or_default(),
            names,
            item_effects: first_of(super::AUGMENT_COMPONENT).map(|s0| {
                Box::new(super::ItemEffects {
                    effects: paths(&s0, 0),
                    casts: boolean(&s0, 1, false),
                })
            }),
        })
    }

    /// Its MaxHealth, stat 2 of its stats.
    #[must_use]
    pub fn max_health(&self) -> Option<f32> {
        self.stats.as_ref()?.get(2).copied()
    }

    /// Whether it carries the component `kind`.
    #[must_use]
    pub fn has(&self, kind: u64) -> bool {
        self.components.contains(&kind)
    }

    /// Whether its player may end it, `UserRequestRemoveEffect` (FACT `FUN_1406bd780`): it holds
    /// [`REMOVABLE_COMPONENT`] and its base f22 is set.
    #[must_use]
    pub fn removable(&self) -> bool {
        let base = self.effect.as_ref().map(|effect| &effect.base);
        self.has(REMOVABLE_COMPONENT) && base.is_some_and(|base| base.removable)
    }

    /// Whether its 0x1DE asks for a tag only an out-of-scope root gives
    /// ([`super::OUT_OF_SCOPE_TAGS`]): no player holds it, so the effect store never applies it
    /// (FACT `FUN_1407354b0` needs all its conditions).
    #[must_use]
    pub fn out_of_scope(&self) -> bool {
        let conditions = self.requirements.iter().flat_map(|r| &r.conditions);
        let mut tags = conditions.flat_map(|condition| match condition {
            Condition::Tags(tags) => &tags[..],
            _ => &[],
        });
        let out = |tag: &String| {
            super::OUT_OF_SCOPE_TAGS
                .iter()
                .any(|(out, _)| out.eq_ignore_ascii_case(tag))
        };
        tags.any(out)
    }

    /// Its form as a familiar's NPC: a creature with a brain follows
    /// its player (the fairy), one with 0x19A and neither a brain nor health rides its player's
    /// bone; `None` for neither.
    #[must_use]
    pub fn familiar_form(&self) -> Option<FamiliarForm> {
        let brained = self.has(BRAIN);
        if self.kind == CREATURE && brained {
            Some(FamiliarForm::Follower)
        } else if self.attached.is_some() && !brained && !self.has(HEALTH) {
            Some(FamiliarForm::Attached)
        } else {
            None
        }
    }

    /// The states a brain's use of it plays: its 0x6C's, its 0x164's, its 0x10E's, its 0x184's,
    /// its 0xBA's, its 0x78's, its 0x72's, its 0x246's where it names one.
    pub fn use_states(&self) -> impl Iterator<Item = &str> {
        let throw = self
            .thrower
            .as_deref()
            .into_iter()
            .map(|throw| throw.state.as_str());
        let swing = self
            .swing
            .as_deref()
            .into_iter()
            .map(|swing| swing.state.as_str());
        let cast = self
            .self_cast
            .as_deref()
            .into_iter()
            .map(|cast| cast.state.as_str());
        let channel = self
            .channel
            .as_deref()
            .into_iter()
            .map(|channel| channel.state.as_str());
        let shot = self
            .shooter
            .as_deref()
            .into_iter()
            .map(|shooter| shooter.state.as_str());
        let leap = self
            .leap
            .iter()
            .flat_map(|leap| leap.states.iter().map(String::as_str));
        swing
            .chain(
                self.timed
                    .as_deref()
                    .into_iter()
                    .flat_map(super::TimedUse::states),
            )
            .chain(cast)
            .chain(channel)
            .chain(shot)
            .chain(leap)
            .chain(throw)
            .chain(
                (self.pattern.iter())
                    .map(|pattern| pattern.state.as_str())
                    .filter(|state| !state.is_empty()),
            )
    }

    /// Whether it is an effect written inline in another prefab ([`Prefabs::get`]), which no file
    /// names.
    #[must_use]
    pub fn is_inline(&self) -> bool {
        self.path.contains(INLINE_MARK)
    }

    /// What it lists, when it is an inline 0x5C: a spawn list with no time of its own, whose list
    /// is what lands.
    #[must_use]
    pub fn inline_list(&self) -> Option<&[String]> {
        match &self.effect.as_ref()?.detail {
            EffectDetail::Apply(list) if self.is_inline() => Some(&list.effects),
            _ => None,
        }
    }

    /// Whether a spawn of it is a player's minion: it holds a behaviour (0xDE) and health (0x02).
    #[must_use]
    pub fn is_minion(&self) -> bool {
        self.behaviour.is_some() && self.health.is_some()
    }

    /// The factor on a walker's MovementSpeed while it uses this ability: its 0x6C f19's, else its
    /// shooter's lone slow ([`super::Shooter::slow`]).
    #[must_use]
    pub fn use_slow(&self) -> Option<f32> {
        let swing = self.swing.as_deref().and_then(|swing| swing.slow);
        swing.or_else(|| self.shooter.as_deref()?.slow())
    }

    /// Whether a spawn of it is a lure: its 0x140 writes a [`super::REDIRECT_AGGRO_EFFECT`] inline
    /// (the neon ninja's decoy, FACT `FUN_140732310`).
    #[must_use]
    pub fn lures(&self) -> bool {
        let mut inline = self.at_spawn.iter().flat_map(|at_spawn| &at_spawn.inline);
        inline.any(|inline| inline.class == super::REDIRECT_AGGRO_EFFECT)
    }

    /// The details of the effects 0x140 writes inline as components ([`InlineEffect::prefab`]).
    pub fn inline_details(&self) -> impl Iterator<Item = &EffectDetail> + Clone {
        let inline = self.at_spawn.iter().flat_map(|at_spawn| &at_spawn.inline);
        inline.filter_map(|inline| Some(&inline.prefab.as_ref()?.effect.as_ref()?.detail))
    }

    /// Whether it is a 0x11A effect.
    #[must_use]
    pub fn is_spawn(&self) -> bool {
        matches!(
            &self.effect,
            Some(Effect {
                detail: EffectDetail::Spawn(_),
                ..
            })
        )
    }

    /// Its 0x11A's `ThrowTarget` place, when it is a spawner of one.
    #[must_use]
    pub fn thrown(&self) -> Option<&ThrowTarget> {
        match &self.effect.as_ref()?.detail {
            EffectDetail::Spawn(spawn) => spawn.throw.as_deref(),
            _ => None,
        }
    }

    /// Its 0x12E, when it is a slot swap.
    #[must_use]
    pub fn slot_swap(&self) -> Option<&SlotSwap> {
        match &self.effect.as_ref()?.detail {
            EffectDetail::SlotSwap(swap) => Some(swap),
            _ => None,
        }
    }

    /// Its 0x1AA, when it is a polymorph.
    #[must_use]
    pub fn polymorph(&self) -> Option<&Polymorph> {
        match &self.effect.as_ref()?.detail {
            EffectDetail::Polymorph(form) => Some(form),
            _ => None,
        }
    }

    /// Its 0x1CE, when it is fuel tiers.
    #[must_use]
    pub fn fuel_tiers(&self) -> Option<&FuelTiers> {
        match &self.effect.as_ref()?.detail {
            EffectDetail::FuelTiers(tiers) => Some(tiers),
            _ => None,
        }
    }

    /// Whether a spawn of it is a body: health and no brain, and an inline 0x12C that fires at its
    /// death (FACT, the install: the bard's crystal, the Battle Royale bear trap, the turret mines;
    /// ours, that it stands as a fuse does, `libretrv_world::ability_entities`).
    #[must_use]
    pub fn is_body(&self) -> bool {
        self.health.is_some()
            && self.behaviour.is_none()
            && self.max_health().is_some_and(|max| max > 0.0)
            && (self.inline_details())
                .any(|detail| matches!(detail, EffectDetail::Trigger(t) if t.on_death))
    }

    /// Whether a spawn of it is a fuse: a body with an inline 0x13C too (OBSERVED, the bombs).
    #[must_use]
    pub fn is_fuse(&self) -> bool {
        self.is_body()
            && (self.inline_details()).any(|detail| matches!(detail, EffectDetail::Periodic(_)))
    }

    /// Whether a spawn of it is a fuse on the mob side: a fuse whose 0x0C f1 is 2, the mob team,
    /// where every other fuse writes 1 (FACT, the install: the Dracolyte's idols alone; ours, what
    /// trvd makes of it, `libretrv_world::ability_entities`).
    #[must_use]
    pub fn on_mob_side(&self) -> bool {
        self.team == Some(2) && self.is_fuse()
    }

    /// The entries of its 0x2A6, none for any other prefab: its draw leaves out one whose chain the
    /// engine does not run (ours), so a readiness walk judges each
    /// apart ([`Prefabs::reach`]).
    #[must_use]
    pub fn drawn_apart(&self) -> &[(String, f32)] {
        match self.effect.as_ref().map(|effect| &effect.detail) {
            Some(EffectDetail::RandomListener(random)) => &random.entries,
            _ => &[],
        }
    }

    /// The prefabs it names through the fields read (module docs): its hits' f16, its effect's
    /// lists and entries, what it spawns and applies at spawn or in its area, its brain's
    /// abilities, a shooter's bullets and a self-cast's effects; not a swap's ([`Swap`]).
    #[must_use]
    pub fn reaches(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self
            .hits
            .iter()
            .flat_map(|(_, _, hit)| [hit.on_hit.as_str(), hit.second_effect.as_str()])
            .collect();
        if let Some(effect) = &self.effect {
            effect.reaches(&mut out);
        }
        if let Some(at_spawn) = &self.at_spawn {
            for inline in &at_spawn.inline {
                // A ranked creature's runs at its birth alone ([`super::RANKED_INLINE_CLASS`]).
                let ranked = inline.class == super::RANKED_INLINE_CLASS;
                match inline.prefab.as_ref().and_then(|held| held.effect.as_ref()) {
                    Some(effect) if !ranked => effect.reaches(&mut out),
                    Some(_) => {}
                    None => out.extend(inline.effects.iter().map(String::as_str)),
                }
            }
            out.extend(at_spawn.effects.iter().map(String::as_str));
        }
        let held = self.timed.as_deref().and_then(|timed| timed.held.as_ref());
        if let Some(effect) = held.and_then(|held| held.effect.as_ref()) {
            effect.reaches(&mut out);
        }
        out.extend(self.text_keys.iter().map(|key| key.effect.as_str()));
        out.extend(self.pickup_effects.iter().map(String::as_str));
        out.extend(self.area_effect.iter().map(|area| area.effect.as_str()));
        if let Some(spawner) = &self.spawner {
            out.push(&spawner.prefab);
            out.extend(spawner.field_9.iter().map(String::as_str));
        }
        if let Some(projectile) = &self.projectile {
            out.push(&projectile.heal.on_target);
            out.push(&projectile.heal.on_healer);
        }
        out.extend(
            self.sequences
                .iter()
                .flat_map(|sequence| sequence.abilities.iter().map(String::as_str)),
        );
        if let Some(shooter) = &self.shooter {
            out.extend(shooter.bullets.iter().map(String::as_str));
        }
        out.extend(
            self.thrower
                .iter()
                .map(|throw| throw.thrower.bullet.as_str()),
        );
        out.extend(
            self.pattern
                .iter()
                .flat_map(|pattern| pattern.spawns.iter().map(String::as_str)),
        );
        let cast = self
            .self_cast
            .as_deref()
            .into_iter()
            .flat_map(|cast| &cast.effects);
        out.extend(cast.map(String::as_str));
        out.extend(self.upgrades.iter().flat_map(FuelUpgrades::effects));
        out.retain(|path| !path.is_empty());
        out
    }

    /// The conditions it holds, which its holder or its mind tests: its requirements', its brain's
    /// sequences' and its phases' ways', in that order.
    pub fn conditions(&self) -> impl Iterator<Item = &Condition> {
        let requirements = self.requirements.iter().flat_map(|r| &r.conditions);
        let sequences = self.sequences.iter().filter_map(|s| s.condition.as_ref());
        let ways = self.phases.iter().flatten().flatten();
        let phases = ways.filter_map(|way| match &way.rule {
            PhaseRule::Requirement(condition) => Some(condition),
            PhaseRule::Interaction(_) | PhaseRule::Other(_) => None,
        });
        requirements.chain(sequences).chain(phases)
    }

    /// The abilities of its brain's sequences, each once, in the order they first appear: slot `i`
    /// of its 0x16 holds the `i`th (FACT `FUN_14077a9e0`).
    #[must_use]
    pub fn brain_abilities(&self) -> Vec<&str> {
        let mut abilities: Vec<&str> = Vec::new();
        for ability in self
            .sequences
            .iter()
            .flat_map(|sequence| &sequence.abilities)
        {
            if !abilities
                .iter()
                .any(|known| known.eq_ignore_ascii_case(ability))
            {
                abilities.push(ability);
            }
        }
        abilities
    }
}

/// The size of a rigid body's box `KShape` ([`RigidBody::aabb`]); `None` for any other kind.
fn aabb(object: &Object<'_>) -> Option<[f32; 3]> {
    match shape(object)? {
        MeleeShape::Box { size } => Some(size),
        _ => None,
    }
}

/// The capsule of a rigid body's `KShape` ([`BodyCapsule`]); `None` for any other kind.
fn capsule(object: &Object<'_>) -> Option<BodyCapsule> {
    match shape(object)? {
        MeleeShape::Upright { radius, length } => Some(BodyCapsule {
            radius,
            height: length,
        }),
        _ => None,
    }
}

/// The attached shapes of a rigid body's compound `KShape` (kind 6, [`BodyPart`]); none for any
/// other kind.
fn parts(object: &Object<'_>) -> Vec<BodyPart> {
    if object.get(0).and_then(Value::as_zigzag) != Some(COMPOUND) {
        return Vec::new();
    }
    let part = |attached: &Object<'_>| {
        let empty = Object::default();
        let kshape = attached.get(0).and_then(Value::as_object).unwrap_or(&empty);
        let vector = |object: &Object<'_>, field| {
            let items = object.items(field).unwrap_or_default();
            let floats: Vec<f32> = items.iter().filter_map(Value::as_f32).collect();
            <[f32; 3]>::try_from(floats).unwrap_or_default()
        };
        let (radius, core, axis) = match shape(kshape) {
            Some(MeleeShape::Sphere { radius }) => (radius, 0.0, [0.0; 3]),
            // No Titan's holds a box (FACT, 103-457).
            Some(MeleeShape::Box { size }) => (
                size.into_iter().fold(f32::MAX, f32::min) / 2.0,
                0.0,
                [0.0; 3],
            ),
            Some(MeleeShape::Upright { radius, length }) => {
                (radius, (length - 2.0 * radius).abs(), [0.0, 1.0, 0.0])
            }
            Some(MeleeShape::Lengthwise { radius, length }) => {
                (radius, (length - 2.0 * radius).abs(), [0.0, 0.0, 1.0])
            }
            _ => (OTHER_PART_RADIUS, 0.0, [0.0; 3]),
        };
        BodyPart {
            bone: text(attached, 1),
            offset: vector(attached, 2),
            radius,
            core,
            axis,
        }
    };
    objects(object, 6).map(part).collect()
}

/// The first section of a component body, an empty one when it has none (absent fields take
/// their defaults).
fn first<'a>(doc: &Document<'a>) -> Object<'a> {
    doc.sections.first().cloned().unwrap_or_default()
}

/// Every `DamageParameters` of an entity's components ([`DAMAGE_PARAMETERS`], in that list's
/// order: in the component's second section, or its first when that holds none there), with the
/// component and field each sits in.
pub(super) fn hits_of(entity: &binfab::Entity<&[u8]>) -> Vec<(u64, u64, DamageParameters)> {
    DAMAGE_PARAMETERS
        .iter()
        .filter_map(|&(kind, field)| {
            let doc = binfab::parse_sections(entity.component(kind)?);
            let object = |section: Option<&Object<'_>>| {
                section?.get(field)?.as_object().map(DamageParameters::read)
            };
            let parameters =
                object(doc.sections.get(1)).or_else(|| object(doc.sections.first()))?;
            Some((kind, field, parameters))
        })
        .collect()
}

/// The projectile component (FACT `FUN_140787340`, `FUN_140784670`).
const PROJECTILE: u64 = super::PROJECTILE_COMPONENT;

/// The returning projectile (FACT `FUN_140631230`).
const RETURNER: u64 = super::RETURNER_COMPONENT;
/// The explosion component (FACT `FUN_1406d2890`).
const EXPLOSION: u64 = super::EXPLOSION_COMPONENT;
/// The transform's gravity when a prefab leaves it out (FACT, the schema's default).
const DEFAULT_GRAVITY: f32 = -10.0;
/// The entity kind of a creature, whose 0x0 s1 f1 is its `KHealthBarBehavior` (FACT, the NPC
/// class `FUN_14077c110`).
pub(super) const CREATURE: u8 = 0x58;
/// `KHealthBarBehavior::WorldHealth` (FACT, the enum's table at `0x14135bc90`).
const WORLD_HEALTH: i64 = 4;
/// A `KShape`'s compound kind, and the sphere it builds of an attached shape of a kind it does
/// not know (FACT `FUN_1407f2ec0`, `FUN_1407f24d0`).
const COMPOUND: i64 = 6;
/// See [`COMPOUND`].
const OTHER_PART_RADIUS: f32 = 0.5;

// The components of a mob's or a prop's body (FACT, the schema).
const OWN: u64 = 0x00;
pub(super) const HEALTH: u64 = 0x02;
const RIGID_BODY: u64 = 0x0A;
const TEAM: u64 = 0x0C;
const STATS: u64 = 0x0E;
const ABILITY_SLOTS: u64 = 0x16;
/// An interactive chest's kind (0xD8, [`Prefab::chest_kind`]).
const CHEST_COMPONENT: u64 = 0xD8;
const BOUNDS: u64 = 0x2A;
const LOCK: u64 = 0x172;
pub(super) const BRAIN: u64 = 0x56;

/// A brain's 0x56 f6 where it holds none: it takes a target within this (FACT, the brain's
/// constructor's default).
pub const BRAIN_SEARCH: f32 = 11.0;

pub(super) const BEHAVIOUR_HOST: u64 = 0xDE;
const RIG: u64 = 0x50;
/// The footsteps component, its f0 the steps' kind (FACT, the polymorph's start writes it).
const FOOTSTEPS_COMPONENT: u64 = 0xb8;
const ANIMATION_SET: u64 = 0x52;
/// The attachment to its owner's bone (FACT `FUN_1406d3080`, `FUN_14024b270`).
pub const ATTACHED_COMPONENT: u64 = 0x19A;
const PHASES: u64 = 0x270;
const OWNER_CHECK: u64 = 0x210;

/// How a familiar's NPC is with its player ([`Prefab::familiar_form`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FamiliarForm {
    /// It walks after its player, an ally's way.
    #[default]
    Follower,
    /// The client puts it on its player's bone itself: never moved, never sent anything after
    /// its birth (OBSERVED, 9 lives of the Dracolyte's dragon and 1 of the pirate's parrot).
    Attached,
}

/// What a hit takes of its holder, 0x02's clamp (FACT `FUN_1408c1350`, past the damage-taken
/// factor, skipped for a hit of flag bit 2): with `share` (f15) at 0 or above that share of its
/// MaxHealth, whatever the hit, else the hit within `least` (f25, below 0 as 0) and `most` (f24,
/// below 0 no cap).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitClamp {
    /// f15 (default −1).
    pub share: f32,
    /// f24 (default −1).
    pub most: i64,
    /// f25 (default 0).
    pub least: i64,
}

impl HitClamp {
    /// What a hit of `amount` takes of a holder of `max` health.
    #[must_use]
    pub fn taken(&self, amount: f64, max: f64) -> f64 {
        if self.share >= 0.0 {
            return max * f64::from(self.share);
        }
        let most = if self.most < 0 {
            f64::INFINITY
        } else {
            self.most as f64
        };
        amount.max(self.least.max(0) as f64).min(most)
    }

    /// Whether it takes every hit to 0: f15 0, or f24 0 without a share.
    #[must_use]
    pub fn takes_nothing(&self) -> bool {
        self.share == 0.0 || (self.share < 0.0 && self.most == 0)
    }
}

/// 0x210's check at its holder's birth (FACT `FUN_1407363f0`, `FUN_140735cb0`): it goes at once
/// where its owner is not in the world, farther than `range` (f0, when above 0) from it, of
/// another class than `class`, or with `with_owner` (f3) dead. With `class` set the check also
/// runs after the birth (FACT: its further listener). Its f4 and f7 to f10, unset in every
/// Titan's and class's spawn, are not read, nor f11, whose check passes for an owner without a
/// hotbar, a mob.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OwnerCheck {
    /// f0 (default 0).
    pub range: f32,
    /// f2 when f1 is set: the class its owner must be, by the client's number for it (the exe's
    /// class enum, FACT `FUN_1406454f0`).
    pub class: Option<i64>,
    /// f3 (default false).
    pub with_owner: bool,
}

/// A creature's phases, 0x270 f0 ([`Prefab::phases`]).
fn phases(object: &Object<'_>) -> Vec<Vec<PhaseWay>> {
    let ways = |phase: &Object<'_>| -> Vec<PhaseWay> {
        let items = phase.items(0).unwrap_or_default();
        let ways = items.iter().filter_map(|way| way.as_sections()?.first());
        ways.map(PhaseWay::read).collect()
    };
    let items = object.items(0).unwrap_or_default();
    items
        .iter()
        .map(|phase| phase.as_object().map(ways).unwrap_or_default())
        .collect()
}

/// The ability sequences of a brain's first section, f19 ([`Sequence`]), each with an ability path
/// of at most 128 bytes (ours).
fn sequences(brain: &Object<'_>) -> Vec<Sequence> {
    let items = brain.items(19).unwrap_or_default();
    items
        .iter()
        .filter_map(|item| item.as_sections()?.first())
        .filter_map(|sequence| {
            let abilities: Vec<String> = strings(sequence, 0)
                .into_iter()
                .filter(|path| path.len() <= 128)
                .collect();
            let weight = whole(sequence, 2).map_or(1, |weight| u32::try_from(weight).unwrap_or(0));
            let condition = sequence
                .get(4)
                .and_then(Value::as_object)
                .map(Condition::read);
            (!abilities.is_empty()).then_some(Sequence {
                abilities,
                weight,
                condition,
            })
        })
        .collect()
}

/// An effect component: its base and its kind's fields (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    /// Its component, one of [`EFFECT_COMPONENTS`].
    pub component: u64,
    /// Its first section.
    pub base: EffectBase,
    /// Its kind's own fields.
    pub detail: EffectDetail,
}

impl Effect {
    fn read(kind: u64, doc: &Document<'_>) -> Self {
        let empty = Object::default();
        let section = |n: usize| doc.sections.get(n).unwrap_or(&empty);
        let detail = match kind {
            STAT_EFFECT_COMPONENT => EffectDetail::Stats(StatEffect::read(section(1))),
            SHIELD_EFFECT_COMPONENT => EffectDetail::Shield {
                stats: StatEffect::read(section(1)),
                shield: Shield::read(section(2)),
            },
            STUN_COMPONENT => EffectDetail::Stun(Stun {
                freezes_animation: boolean(section(1), 2, true),
                field_3: boolean(section(1), 3, false),
            }),
            DAMAGE_OVER_TIME_COMPONENT => {
                let s1 = section(1);
                let hit = |field| {
                    s1.get(field)
                        .and_then(Value::as_object)
                        .map_or_else(|| DamageParameters::read(&empty), DamageParameters::read)
                };
                EffectDetail::Damage(Box::new(DamageOverTime {
                    start: hit(1),
                    end: hit(2),
                    tick: hit(3),
                    interval: double(s1, 5).unwrap_or(1.0),
                    modifiers: (s1.get(8).and_then(Value::as_object))
                        .map_or_else(Vec::new, |group| Modifier::read_list(group, 0)),
                    growth: float(s1, 11).unwrap_or(0.0),
                    pvp_only: boolean(s1, 13, false),
                }))
            }
            APPLY_EFFECTS_COMPONENT => EffectDetail::Apply(ApplyEffects {
                effects: paths(section(1), 0),
                field_7: paths(section(1), 7),
                held: !boolean(section(1), 2, true),
                ends_children: boolean(section(1), 3, false),
                to_owner: boolean(section(1), 4, false),
                ends_at_begin: boolean(section(1), 6, false),
                delay: float(section(1), 10).map_or(0.0, f64::from),
                icon: text(section(0), 16),
            }),
            INTERCEPT_COMPONENT => EffectDetail::Intercept(Intercept::read(section(1))),
            SPAWN_PREFABS_COMPONENT => {
                EffectDetail::Spawn(SpawnPrefabs::read(section(1), section(2)))
            }
            BARE_EFFECT_COMPONENT => EffectDetail::Bare,
            CLAIM_MODIFIER_COMPONENT => ClaimModifier::read(section(1))
                .map_or(EffectDetail::Other, EffectDetail::ClaimModifier),
            LOOT_MODIFIER_COMPONENT => LootModifier::read(section(1))
                .map_or(EffectDetail::Other, EffectDetail::LootModifier),
            PERIODIC_COMPONENT => EffectDetail::Periodic(Periodic {
                applies: Applies::read(section(1)),
                period: float(section(2), 0).unwrap_or(10.0),
                always: boolean(section(2), 1, false),
                at_once: boolean(section(2), 2, false),
            }),
            TRIGGER_COMPONENT => EffectDetail::Trigger(Trigger::read(section(1), section(2))),
            JUMP_TRIGGER_COMPONENT => EffectDetail::JumpTrigger {
                applies: Applies::read(section(1)),
                phase: whole(section(2), 0).unwrap_or(0),
                field_1: boolean(section(2), 1, false),
            },
            RIDE_TRIGGER_COMPONENT => EffectDetail::RideTrigger {
                applies: Applies::read(section(1)),
                slot: whole(section(2), 0).unwrap_or(-1),
                kind: whole(section(2), 1).unwrap_or(-1),
            },
            BLOCK_TRIGGER_COMPONENT => EffectDetail::BlockTrigger {
                feet: BlockEntry::read_list(section(1), 0),
                body: BlockEntry::read_list(section(1), 1),
                with_caster: boolean(section(1), 4, true),
            },
            PULSE_COMPONENT => EffectDetail::Pulse(Pulse {
                applies: Applies::read(section(1)),
                period: double(section(2), 1).unwrap_or(1.0),
                shape: section(2).get(2).and_then(Value::as_object).and_then(shape),
                bone: text(section(2), 0),
                offset: floats(section(2), 7, [0.0; 3]),
                at_holder: boolean(section(2), 3, false),
                keeps_holder: boolean(section(2), 4, false),
                delay: double(section(2), 6).unwrap_or(0.0),
            }),
            SCALE_COMPONENT => EffectDetail::Scale(GrowthScale {
                scale: floats(section(2), 0, [1.0, 1.0]),
                share: floats(section(2), 1, [0.0, 1.0]),
                factor: float(section(1), 3).unwrap_or(1.0),
            }),
            HEAL_COMPONENT => EffectDetail::Heal {
                heal: (section(1).get(9).and_then(Value::as_object))
                    .map(HealingParameters::read)
                    .unwrap_or_default(),
                resets_save: boolean(section(1), 8, false),
            },
            ANIMATION_COMPONENT => EffectDetail::Animation(PlayAnimation {
                mode: whole(section(1), 0).unwrap_or(0),
                state: text(section(1), 2),
            }),
            COOLDOWN_CHANGE_COMPONENT => EffectDetail::CooldownChange(CooldownChange {
                add: float(section(1), 2).unwrap_or(0.0),
                multiply: float(section(1), 3).unwrap_or(1.0),
                slots: wholes(section(1), 4),
                may_lengthen: boolean(section(1), 5, false),
                except: wholes(section(1), 6),
            }),
            PLAYER_KEYS_COMPONENT => EffectDetail::Keys(TextKey::read_list(section(1))),
            POLYMORPH_COMPONENT => EffectDetail::Polymorph(Polymorph::read(section(1))),
            DRAIN_COMPONENT => EffectDetail::Drain(Drain::read(section(1))),
            TIER_MANAGER_COMPONENT => EffectDetail::TierManager(TierManager::read(section(1))),
            HIT_OVERRIDE_COMPONENT => EffectDetail::HitOverride(Box::new(HitOverride {
                slot_type: whole(section(1), 3).unwrap_or(-1),
                hit: (section(1).get(0).and_then(Value::as_object))
                    .map_or_else(|| DamageParameters::read(&empty), DamageParameters::read),
            })),
            TAUNT_COMPONENT => EffectDetail::Taunt(Taunt {
                taunter: whole(section(1), 3).unwrap_or(Taunt::OWNER),
            }),
            PULL_COMPONENT => EffectDetail::Pull(Pull {
                inner: float(section(1), 2).unwrap_or(0.5),
                outer: float(section(1), 3).unwrap_or(10.0),
                speed: float(section(1), 4).unwrap_or(3.0),
                ramp: float(section(1), 5).unwrap_or(0.8),
                mode: whole(section(1), 6).unwrap_or(0),
                path: whole(section(1), 11).unwrap_or(-1),
            }),
            ABSORB_COMPONENT => EffectDetail::Absorb(Absorb {
                amount: float(section(1), 0).unwrap_or(0.0),
                kind: whole(section(1), 1)
                    .and_then(|kind| u32::try_from(kind).ok())
                    .unwrap_or(0),
                to_parent: whole(section(1), 2) == Some(1),
                removes: boolean(section(1), 5, true),
            }),
            LEECH_COMPONENT => EffectDetail::Leech(Leech {
                health: float(section(1), 3).unwrap_or(0.0),
                energy: float(section(1), 4).unwrap_or(0.0),
                once: boolean(section(1), 2, true),
                cooldown: float(section(0), 9).unwrap_or(0.0),
            }),
            SLOT_COOLDOWN_COMPONENT => EffectDetail::SlotCooldown(SlotCooldown {
                seconds: float(section(1), 0).unwrap_or(0.0),
                slots: wholes(section(1), 1),
            }),
            IMMUNITY_COMPONENT => EffectDetail::Immunity {
                bits: whole(section(1), 0).unwrap_or(1),
            },
            ENERGY_SET_COMPONENT => EffectDetail::SetEnergy(SetEnergy {
                start: float(section(1), 0).unwrap_or(-1.0),
                end: float(section(1), 3).unwrap_or(-1.0),
                most: whole(section(1), 4).unwrap_or(-1),
            }),
            AURA_COMPONENT => EffectDetail::Aura(Aura {
                list: ApplyEffects {
                    effects: paths(section(1), 0),
                    held: !boolean(section(1), 2, false),
                    ends_children: boolean(section(1), 3, true),
                    icon: text(section(0), 16),
                    ..ApplyEffects::default()
                },
                one_per_caster: boolean(section(1), 6, false),
                keeps_with_source: boolean(section(1), 7, false),
            }),
            ENERGY_VFX_COMPONENT => EffectDetail::EnergyVfx {
                runs: section(1).items(0).is_some_and(|infos| !infos.is_empty()),
            },
            COOLDOWN_WATCH_COMPONENT => EffectDetail::CooldownWatch {
                applies: Applies::read(section(1)),
                key: section(2).str(0).map(prefab_key).unwrap_or_default(),
            },
            SAVE_BLOCK_COMPONENT => EffectDetail::SaveBlock {
                pvp_only: boolean(section(1), 2, false),
            },
            USE_SLOT_COMPONENT => EffectDetail::UseSlot {
                slot_type: whole(section(1), 0).unwrap_or(-1),
            },
            GRAPPLE_ATTACH_COMPONENT => EffectDetail::GrappleAttach(GrappleAttach {
                slot_types: wholes(section(1), 1),
                takes_off: section(1).items(2).is_some_and(|taken| !taken.is_empty()),
            }),
            TRANSMUTE_COMPONENT => EffectDetail::Transmute(Transmute {
                slot_type: whole(section(1), 1).unwrap_or(-1),
                entries: objects(section(1), 0)
                    .map(|entry| Transmutation {
                        to: whole(entry, 0).unwrap_or(0),
                        from: whole(entry, 1).unwrap_or(0),
                        mode: whole(entry, 2).unwrap_or(0),
                    })
                    .collect(),
            }),
            REDIRECT_COMPONENT => EffectDetail::Redirect(Redirect {
                health: float(section(1), 0).unwrap_or(1.0),
                energy: float(section(1), 1).unwrap_or(1.0),
            }),
            SLOT_HIDE_COMPONENT => EffectDetail::SlotHide(SlotHide {
                slot: whole(section(1), 2).unwrap_or(0),
                reason: whole(section(1), 3).unwrap_or(0),
                hides: boolean(section(1), 4, false),
            }),
            RANDOM_EFFECT_COMPONENT => EffectDetail::Random(RandomEffect::read(section(1))),
            RANDOM_LISTENER_COMPONENT => EffectDetail::RandomListener(RandomEffect {
                unique: boolean(section(2), 0, false),
                ..RandomEffect::read(section(1))
            }),
            USE_TRIGGER_COMPONENT => EffectDetail::UseTrigger(UseTrigger {
                applies: Applies::read(section(1)),
                cooldown: double(section(2), 0).unwrap_or(0.0),
                chance: float(section(2), 2).unwrap_or(1.0),
                on_consume: boolean(section(2), 3, false),
                item_type: whole(section(2), 4).unwrap_or(-1),
            }),
            PLAYER_EVENT_COMPONENT => EffectDetail::PlayerEvent(PlayerEvent {
                applies: Applies::read(section(1)),
                on_magic_find: boolean(section(2), 0, false),
                on_dungeon_done: boolean(section(2), 1, false),
                cooldown: double(section(2), 2).unwrap_or(0.0),
                chance: double(section(2), 3).map_or(1.0, |chance| chance as f32),
            }),
            FORCED_USE_COMPONENT => EffectDetail::ForcedUse {
                stats: StatEffect::read_group(section(1), 3),
                slot_type: whole(section(1), 2).unwrap_or(0),
            },
            REFLECT_COMPONENT => EffectDetail::Reflect(Reflect {
                share: float(section(1), 2).unwrap_or(1.0),
                holder_fx: text(section(1), 3),
                attacker_fx: text(section(1), 4),
                spared_tags: strings(section(1), 5),
            }),
            ONE_TIME_COMPONENT => EffectDetail::Once(Applies::read(section(1))),
            RESIZE_COMPONENT => EffectDetail::Resize {
                factor: float(section(1), 3).unwrap_or(1.0),
                other_parts: boolean(section(1), 6, false),
            },
            SLOT_SWAP_COMPONENT => EffectDetail::SlotSwap(SlotSwap {
                plays: whole(section(1), 8).unwrap_or(0),
                picker: whole(section(1), 9).unwrap_or(0),
                ends_at_begin: boolean(section(1), 2, false),
                ends_mid_use: boolean(section(1), 16, true),
            }),
            FUEL_CHANGE_COMPONENT => EffectDetail::Fuel {
                kind: whole(section(1), 0)
                    .and_then(|kind| u32::try_from(kind).ok())
                    .unwrap_or(0),
                amount: float(section(1), 1).unwrap_or(0.0),
            },
            RENEW_COMPONENT => EffectDetail::Renew(Renew {
                effects: paths(section(1), 0),
                by_source: boolean(section(1), 1, false),
            }),
            REMOVE_COMPONENT => EffectDetail::Remove(Remove {
                paths: paths(section(1), 0),
                tags: strings(section(1), 1),
            }),
            FUEL_TIERS_COMPONENT => EffectDetail::FuelTiers(FuelTiers {
                kind: whole(section(1), 0)
                    .and_then(|kind| u32::try_from(kind).ok())
                    .unwrap_or(0),
                tiers: objects(section(1), 1)
                    .map(|tier| (float(tier, 0).unwrap_or(0.0), paths(tier, 1)))
                    .collect(),
                cumulative: boolean(section(1), 2, false),
                holds_begins: boolean(section(1), 4, false),
                ends_tiers: boolean(section(1), 5, true),
            }),
            SWAP_COMPONENT => EffectDetail::Swap(
                objects(section(1), 2)
                    .map(|pair| Swap {
                        from: pair.str(0).map(prefab_key).unwrap_or_default(),
                        to: pair.str(1).map(prefab_key).unwrap_or_default(),
                    })
                    .collect(),
            ),
            super::BLOCK_CONVERTER => super::converter::transformer(doc)
                .map_or(EffectDetail::Other, EffectDetail::Convert),
            DAMAGE_MODIFIER_COMPONENT => {
                EffectDetail::DamageModifier(DamageModifier::read(section(1)))
            }
            SHAPED_HIT_COMPONENT => {
                let s1 = section(1);
                let part = |field| s1.get(field).and_then(Value::as_object).unwrap_or(&empty);
                EffectDetail::ShapedHit(Box::new(ShapedHit {
                    hit: DamageParameters::read(part(0)),
                    finder: Finder::of(part(1), s1),
                    blocks: super::converter::shaped_part([s1, section(2)]),
                }))
            }
            TELEPORT_EFFECT_COMPONENT => EffectDetail::Teleport {
                swap: boolean(section(1), 7, false),
            },
            HIT_GATE_COMPONENT => {
                let poly = section(1).get(0).and_then(Value::as_object);
                let numbers = poly.and_then(|poly| poly.get(1)?.as_object());
                EffectDetail::Gate {
                    class: poly.map(|poly| text(poly, 0)).unwrap_or_default(),
                    value: numbers.and_then(|numbers| float(numbers, 0)).unwrap_or(0.0),
                }
            }
            CRIT_ON_TAGS_COMPONENT => EffectDetail::CritOnTags(CritOnTags {
                chance: float(section(1), 0).unwrap_or(0.0),
                dealer: strings(section(1), 1),
                target: strings(section(1), 2),
                dealer_all: boolean(section(1), 3, false),
                target_all: boolean(section(1), 4, false),
            }),
            _ => EffectDetail::Other,
        };
        Self {
            component: kind,
            base: EffectBase::read(section(0)),
            detail,
        }
    }

    /// The 0x224 `s0`, whose base is every field's default: it holds until taken off.
    fn equipment_ability(s0: &Object<'_>) -> Self {
        let variants = objects(s0, 2).map(|entry| {
            let field = |number| whole(entry, number).unwrap_or(0);
            (field(0), field(1))
        });
        Self {
            component: EQUIPMENT_ABILITY_COMPONENT,
            base: EffectBase::read(&Object::default()),
            detail: EffectDetail::EquipmentAbility(EquipmentAbility {
                picker_slot: whole(s0, 0).unwrap_or(-1),
                weapon_slot: whole(s0, 1).unwrap_or(-1),
                variants: variants.collect(),
                class: whole(s0, 3).unwrap_or(0),
            }),
        }
    }

    /// A 0x1D4's detail, by the 0x4E beside it.
    fn with_drop(mut self, table: Option<&Object<'_>>) -> Self {
        if let (DROP_COMPONENT, Some(table)) = (self.component, table) {
            self.detail = EffectDetail::Drop(PickupDrop::read(table));
        }
        self
    }

    fn reaches<'a>(&'a self, out: &mut Vec<&'a str>) {
        match &self.detail {
            EffectDetail::Damage(damage) => {
                for hit in [&damage.start, &damage.end, &damage.tick] {
                    out.push(&hit.on_hit);
                    out.push(&hit.second_effect);
                }
            }
            EffectDetail::Apply(apply) | EffectDetail::Aura(Aura { list: apply, .. }) => {
                out.extend(apply.effects.iter().map(String::as_str));
                out.extend(apply.field_7.iter().map(String::as_str));
            }
            EffectDetail::Intercept(intercept) => {
                for entry in &intercept.entries {
                    out.push(&entry.into);
                    out.extend(entry.intercepts.iter().map(String::as_str));
                }
            }
            EffectDetail::Spawn(spawn) => {
                out.extend(spawn.prefabs.iter().map(String::as_str));
                out.extend(spawn.field_14.iter().map(String::as_str));
            }
            EffectDetail::Heal { heal, .. } => {
                out.push(&heal.on_target);
                out.push(&heal.on_healer);
            }
            EffectDetail::ShapedHit(shaped) => {
                out.push(&shaped.hit.on_hit);
                out.push(&shaped.hit.second_effect);
            }
            EffectDetail::Keys(keys) => out.extend(keys.iter().map(|key| key.effect.as_str())),
            EffectDetail::FuelTiers(fuel) => {
                out.extend(
                    fuel.tiers
                        .iter()
                        .flat_map(|(_, paths)| paths)
                        .map(String::as_str),
                );
            }
            EffectDetail::TierManager(manager) => {
                out.extend(manager.tiers.iter().flatten().map(String::as_str));
            }
            EffectDetail::Drop(drop) => out.push(&drop.item),
            EffectDetail::Random(random) | EffectDetail::RandomListener(random) => {
                out.extend(random.entries.iter().map(|(path, _)| path.as_str()));
            }
            EffectDetail::Once(applies)
            | EffectDetail::Periodic(Periodic { applies, .. })
            | EffectDetail::Trigger(Trigger { applies, .. })
            | EffectDetail::UseTrigger(UseTrigger { applies, .. })
            | EffectDetail::PlayerEvent(PlayerEvent { applies, .. })
            | EffectDetail::JumpTrigger { applies, .. }
            | EffectDetail::RideTrigger { applies, .. }
            | EffectDetail::CooldownWatch { applies, .. }
            | EffectDetail::Pulse(Pulse { applies, .. }) => out.push(&applies.effect),
            EffectDetail::BlockTrigger { feet, body, .. } => {
                out.extend(feet.iter().chain(body).map(|entry| entry.effect.as_str()));
            }
            EffectDetail::Stats(_)
            | EffectDetail::Shield { .. }
            | EffectDetail::Stun(_)
            | EffectDetail::Bare
            | EffectDetail::Scale(_)
            | EffectDetail::Resize { .. }
            | EffectDetail::Animation(_)
            | EffectDetail::CooldownChange(_)
            | EffectDetail::SlotHide(_)
            | EffectDetail::Polymorph(_)
            | EffectDetail::Drain(_)
            | EffectDetail::Swap(_)
            | EffectDetail::SlotSwap(_)
            | EffectDetail::Fuel { .. }
            | EffectDetail::Renew(_)
            | EffectDetail::Remove(_)
            | EffectDetail::EquipmentAbility(_)
            | EffectDetail::Convert(_)
            | EffectDetail::DamageModifier(_)
            | EffectDetail::HitOverride(_)
            | EffectDetail::Taunt(_)
            | EffectDetail::Pull(_)
            | EffectDetail::Redirect(_)
            | EffectDetail::Absorb(_)
            | EffectDetail::Leech(_)
            | EffectDetail::SlotCooldown(_)
            | EffectDetail::Immunity { .. }
            | EffectDetail::Transmute(_)
            | EffectDetail::SetEnergy(_)
            | EffectDetail::Teleport { .. }
            | EffectDetail::CritOnTags(_)
            | EffectDetail::EnergyVfx { .. }
            | EffectDetail::GrappleAttach(_)
            | EffectDetail::SaveBlock { .. }
            | EffectDetail::UseSlot { .. }
            | EffectDetail::ForcedUse { .. }
            | EffectDetail::Reflect(_)
            | EffectDetail::ClaimModifier(_)
            | EffectDetail::LootModifier(_)
            | EffectDetail::Gate { .. }
            | EffectDetail::Other => {}
        }
    }
}

/// When a held copy of an effect is refreshed, its base's f6, f8 and f18 (FACT `FUN_1406bbd20`):
/// only with f6, while its refreshes stay below f8 when that is above 0, and with f18 by its own
/// caster alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refreshes {
    /// Field 6.
    pub refreshable: bool,
    /// Field 8.
    pub most: i64,
    /// Field 18.
    pub own_caster: bool,
}

impl Refreshes {
    fn read(object: &Object<'_>) -> Self {
        Self {
            refreshable: boolean(object, 6, false),
            most: whole(object, 8).unwrap_or(0),
            own_caster: boolean(object, 18, false),
        }
    }

    /// Whether a held copy refreshed `count` times takes a refresh, from its own caster when `own`.
    #[must_use]
    pub fn lets(self, count: u32, own: bool) -> bool {
        let below = self.most <= 0 || i64::from(count) < self.most;
        self.refreshable && below && (own || !self.own_caster)
    }
}

/// The effect base, the first section of every effect component (module docs; FACT, the
/// schema's defaults for the fields a prefab leaves out).
#[derive(Debug, Clone, PartialEq)]
pub struct EffectBase {
    /// Field 3 (default true): false refuses it in a PvP world (FACT CanApply `FUN_1406bbe00`
    /// while `FUN_14092d550` is set).
    pub world_check: bool,
    /// Field 4: the duration in seconds; negative never ends (default −3.4 × 10³⁸).
    pub duration: f32,
    /// Field 7 (default 1): the duration's factor on a player (FACT `FUN_1406bc110`).
    pub player_factor: f32,
    /// Field 10: refused on a holder that holds the same prefab (FACT `FUN_1406bbe00`).
    pub unique: bool,
    /// Field 11: refused on a holder carrying any of these tags (FACT `FUN_1407a2200`).
    pub immunity: Vec<String>,
    /// Field 22: its player may end it from its icon, where its prefab holds
    /// [`REMOVABLE_COMPONENT`] (FACT `FUN_1406bd780`).
    pub removable: bool,
    /// Field 25 (default 1): the duration's factor (FACT `FUN_1406bc110`).
    pub factor: f32,
}

impl EffectBase {
    fn read(object: &Object<'_>) -> Self {
        Self {
            world_check: boolean(object, 3, true),
            duration: float(object, 4).unwrap_or(f32::MIN),
            player_factor: float(object, 7).unwrap_or(1.0),
            unique: boolean(object, 10, false),
            immunity: strings(object, 11),
            removable: boolean(object, 22, false),
            factor: float(object, 25).unwrap_or(1.0),
        }
    }
}

/// An effect kind's own fields (module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum EffectDetail {
    /// 0x110.
    Stats(StatEffect),
    /// 0x3B6, a hit gate on its holder's combat input (FACT gap-2-7 §7.1): its own section's
    /// `polymorphicobject` f0, its class (`ranged`, `antisolo`) and that class's f0 (the
    /// `ranged` 5.0). What each class tests is UNKNOWN; trvd runs `ranged` alone
    /// ([`crate::tables`] users).
    Gate {
        /// The class.
        class: String,
        /// Its f0.
        value: f32,
    },
    /// 0x106: its modifiers and its shield.
    Shield {
        /// Its second section, as 0x110's.
        stats: StatEffect,
        /// Its third section.
        shield: Shield,
    },
    /// 0x1E4.
    Stun(Stun),
    /// 0x138 (boxed: three hits).
    Damage(Box<DamageOverTime>),
    /// 0x5C.
    Apply(ApplyEffects),
    /// 0x1B4.
    Intercept(Intercept),
    /// 0x11A.
    Spawn(SpawnPrefabs),
    /// 0x1D2: the base alone.
    Bare,
    /// 0x1D6 (s1; FACT `FUN_1406e5e90`).
    Heal {
        /// s1 f9.
        heal: HealingParameters,
        /// s1 f8: after the heal its holder's last death save is forgotten, health f11 set to −10,
        /// so its next lethal hit is saved whatever the 10 s rule says (FACT `FUN_1408c1be0`; the
        /// Death-Defying Vial's `use_flask_health_30_reset_death_save` alone).
        resets_save: bool,
    },
    /// 0x13C.
    Periodic(Periodic),
    /// 0x12C.
    Trigger(Trigger),
    /// 0x1E0.
    UseTrigger(UseTrigger),
    /// 0x2A2.
    PlayerEvent(PlayerEvent),
    /// 0x230: its modifiers held as a 0x110's, for its base's time (FACT `FUN_14061ec80` puts
    /// s1.f3 on as the stat kinds do); while it is held, each tick, unless its holder is using an
    /// item, the item bound at `slot_type` (its 0x144's redirect followed) has its cooldown entry
    /// zeroed and is used, as a key press would (FACT `FUN_14061eb00`, `FUN_14061ea60`,
    /// `FUN_14065c170`, `FUN_140763d50`): the Berserker's 17, the basic attack. That use is the
    /// combat input's, which on a player begins at its own client and reaches the server as a
    /// begin (INFERRED), so the server holds the modifiers alone (ours).
    ForcedUse {
        /// s1 f3, a `ModDataGroup` as 0x110's f4.
        stats: StatEffect,
        /// s1 f2 (default 0).
        slot_type: i64,
    },
    /// 0x2A0.
    Reflect(Reflect),
    /// 0x388: what a jump of its holder applies to it, at once, a held copy from the same caster
    /// refreshed (FACT `FUN_140687030`, `FUN_1406c16c0`).
    JumpTrigger {
        /// s1.
        applies: Applies,
        /// s2 f0: the jump's phase it fires at, `Started` 0 alone ever heard ([`JUMP_STARTED`];
        /// FACT: its listener leaves the slots of `Ended` 1 and `Landed` 2 empty).
        phase: i64,
        /// s2 f1, unread (UNKNOWN; the jump thruster's alone sets it).
        field_1: bool,
    },
    /// 0x5A: what its holder holds while it rides as s2 asks, applied at its add or at a ride
    /// change, unless held from it already, and removed at the ride's end, at a change of kind
    /// away from s2 f1 and at its own end (FACT `FUN_1406fa050`, `FUN_1406c16c0`,
    /// `FUN_1406c1650`).
    RideTrigger {
        /// s1.
        applies: Applies,
        /// s2 f0: the slot type of a conveyance whose mount fires it, the wings' 13 (FACT); −1
        /// none.
        slot: i64,
        /// s2 f1: the conveyance kind a change to fires it and a change from removes, the wings'
        /// 2 (FACT); −1 none.
        kind: i64,
    },
    /// 0x310: at a change of the block id under its holder's feet, or at its body, first ends
    /// what each tracked entry whose list no longer matches applied, then applies each entry that
    /// matches and is not held from it (FACT `FUN_14062c830`, `FUN_14062c590`).
    BlockTrigger {
        /// s1 f0: the entries the block under the feet runs.
        feet: Vec<BlockEntry>,
        /// s1 f1: the entries the block at the body runs, 0x26 f1's.
        body: Vec<BlockEntry>,
        /// s1 f4 (default true): what it applies is cast by its own caster, else by its holder
        /// (ours: trvd needs a caster).
        with_caster: bool,
    },
    /// 0x108.
    Pulse(Pulse),
    /// 0x2BC.
    Scale(GrowthScale),
    /// 0x2BA.
    Animation(PlayAnimation),
    /// 0x22C.
    CooldownChange(CooldownChange),
    /// 0x278: what the keys of its player's animation apply to it.
    Keys(Vec<TextKey>),
    /// 0x298: the slot type it hides while held.
    SlotHide(SlotHide),
    /// 0x1AA.
    Polymorph(Polymorph),
    /// 0x25E.
    Drain(Drain),
    /// 0x37E.
    TierManager(TierManager),
    /// 0x226: one of its entries, by weight.
    Random(RandomEffect),
    /// 0x2A6: the effect of one of its entries, each a [`UseTrigger`], by weight, applied once as
    /// 0x226 applies an entry; a picked entry that is missing, or no 0x1E0, gives nothing (FACT
    /// `FUN_140797620`, `FUN_140797330`).
    RandomListener(RandomEffect),
    /// 0x236: what it applies to its holder at its add.
    Once(Applies),
    /// 0x1D4 with its 0x4E: pickups for the players near.
    Drop(PickupDrop),
    /// 0x156: its holder's drawn size and box times `factor` while held.
    Resize {
        /// s1 f3 (default 1).
        factor: f32,
        /// s1 f6: other components take the factor (FACT `FUN_140736f10`).
        other_parts: bool,
    },
    /// 0x282: the abilities it swaps.
    Swap(Vec<Swap>),
    /// 0x12E: a swap of slot types, which names no prefab and so adds no ability.
    SlotSwap(SlotSwap),
    /// 0x20C: s1 f0 the fuel type and f1 the amount its start adds, or spends when below 0.
    Fuel {
        /// s1 f0.
        kind: u32,
        /// s1 f1.
        amount: f32,
    },
    /// 0x1CE.
    FuelTiers(FuelTiers),
    /// 0x1C8: what it restarts, which it puts on nothing new.
    Renew(Renew),
    /// 0x2F6: what it ends on its holder.
    Remove(Remove),
    /// 0x224: which variant a picker plays by the weapon.
    EquipmentAbility(EquipmentAbility),
    /// 0x1F4 in its `TransformerPrefab` mode.
    Convert(super::BlockTransformer),
    /// 0x20A.
    DamageModifier(DamageModifier),
    /// 0x2FE (boxed: a hit and a finder).
    ShapedHit(Box<ShapedHit>),
    /// 0x276 (boxed: a hit).
    HitOverride(Box<HitOverride>),
    /// 0x296.
    Taunt(Taunt),
    /// 0x23E.
    Pull(Pull),
    /// 0x32C.
    Redirect(Redirect),
    /// 0x260.
    Absorb(Absorb),
    /// 0x232.
    Leech(Leech),
    /// 0x322.
    SlotCooldown(SlotCooldown),
    /// 0x17A: s1 f0, the bits it sets in its holder's health +0x590 while held (default 1, `Spawn`;
    /// 2 `PrivilegeLevel`, 4 `Dodge`, FACT the name table `0x1413587f0`).
    Immunity {
        /// s1 f0.
        bits: i64,
    },
    /// 0x3E6.
    Transmute(Transmute),
    /// 0x7D8.
    SetEnergy(SetEnergy),
    /// 0x14A, at its start: its holder goes to the side of its 0x0C f2 entity it faces, or with
    /// `swap` (s1 f7) that entity to its holder's, a body's width off, at the other's height, else
    /// onto the other where that box meets a block; then it ends (FACT `FUN_1407a33e0`,
    /// `FUN_1407a2f30`). Its from and to spots and their particles (s1 f2, f3, f5, f6) are not
    /// sent.
    Teleport {
        /// Field 7.
        swap: bool,
    },
    /// 0x2DA.
    CritOnTags(CritOnTags),
    /// 0x240.
    Aura(Aura),
    /// 0x7DA.
    EnergyVfx {
        /// s1 f0 holds an `EnergyEffectInfo`, which the authority runs and trvd does not.
        runs: bool,
    },
    /// 0x27E.
    GrappleAttach(GrappleAttach),
    /// 0x2B0: on the authority, at its add while its player holder's cooldown of `key` runs (no
    /// charge, time left) and at each start of it, `applies` goes on its holder at the next tick,
    /// its child, and that cooldown's completion ends what it applied (FACT `FUN_14065dae0`, the
    /// listener slots `0x14065d830` and `0x14065d7b0`, the queue `FUN_14065d930`).
    CooldownWatch {
        /// s1.
        applies: Applies,
        /// s2 f0: the cooldown's path ([`prefab_key`]; the exe compares it without case).
        key: String,
    },
    /// 0x2C4: while held, its holder has no death save; with `pvp_only` outside a PvP match it
    /// removes itself at its start (FACT `FUN_14066f780`; "in a PvP match" INFERRED for the
    /// holder's 0x248 +0x190).
    SaveBlock {
        /// s1 f2.
        pvp_only: bool,
    },
    /// 0x234: at its apply, its holder's bar item of the slot type `slot_type` (s1 f0) is used as
    /// its use runs, its count above 0: one consumed and its 0x10E f2 on, with no CanBegin, no
    /// animation and no cooldown (FACT `FUN_1407b5340` → `FUN_1407430e0`; `libretrv_world::flask`).
    UseSlot {
        /// s1 f0 (default −1).
        slot_type: i64,
    },
    /// 0x39A, with at least one entry.
    ClaimModifier(ClaimModifier),
    /// 0x394, with at least one entry: the loot tables it adds while held.
    LootModifier(Vec<LootModifier>),
    /// A kind not read in detail (its number is [`Effect::component`]).
    Other,
}

/// One `LootModifer` of a 0x394's s1 f0 (FACT, the exe's type of that name, `FUN_1406f25a0`):
/// while its effect is held, loot from a source carrying `tag` (any, when empty) also rolls the
/// server's table `table`. The Drop Booster's adds `LootTable_Gearcrafting_Dropbooster` to
/// `lairchest` and `dungeonchest`, the prismatic essences' `LootTable_Prismatic` to a plant
/// (FACT, the install); every table is server-side, data/loot_tags.yaml holds trvd's.
#[derive(Debug, Clone, PartialEq)]
pub struct LootModifier {
    /// Field 0: the source's tag, empty for any.
    pub tag: String,
    /// Field 1: the table.
    pub table: String,
    /// Field 2 (default 1; 0 on every install entry), its meaning UNKNOWN.
    pub factor: f32,
    /// Field 3 (default false), its meaning UNKNOWN (true on the Crystal Gathering Potion's
    /// lockbox and piñata entries).
    pub flag: bool,
}

impl LootModifier {
    /// The entries of a 0x394's s1; `None` when it lists none with a table.
    fn read(s1: &Object<'_>) -> Option<Vec<Self>> {
        let entry = |entry: &Object<'_>| {
            let table = text(entry, 1);
            (!table.is_empty()).then(|| Self {
                tag: text(entry, 0),
                table,
                factor: float(entry, 2).unwrap_or(1.0),
                flag: boolean(entry, 3, false),
            })
        };
        let entries: Vec<Self> = objects(s1, 0).filter_map(entry).collect();
        (!entries.is_empty()).then_some(entries)
    }
}

/// The 0x39A's s1 (FACT): while it is held, a claim paid
/// to its holder gives each of `items` it holds times its factor, the extra at most what `coins`
/// leaves, counted in s1 f2; at `coins` given the effect ends. Below 1, `coins` sets no limit.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimModifier {
    /// s1 f0: `{0: item path, 1: factor}`, in the file's order.
    pub items: Vec<(String, f32)>,
    /// s1 f1 (default 0): the extra it gives in all.
    pub coins: i64,
}

impl ClaimModifier {
    /// The modifier of an s1; `None` when it lists no item with a factor.
    fn read(s1: &Object<'_>) -> Option<Self> {
        let entry = |entry: &Object<'_>| Some((entry.str(0)?.to_owned(), float(entry, 1)?));
        let items: Vec<(String, f32)> = objects(s1, 0).filter_map(entry).collect();
        let coins = whole(s1, 1).unwrap_or(0);
        (!items.is_empty()).then_some(Self { items, coins })
    }
}

/// The 0x27E (s1; FACT `FUN_1406e0bc0`, `FUN_1406e3d40`): at its start on an entity, its owner's
/// bar item at each of `slot_types` whose use is a live grapple is held to where the entity is,
/// once; its end takes its f2 off the owner, which none on the install lists, so one that does is
/// unread.
#[derive(Debug, Clone, PartialEq)]
pub struct GrappleAttach {
    /// Field 1.
    pub slot_types: Vec<i64>,
    /// Field 2 is not empty.
    pub takes_off: bool,
}

impl EffectDetail {
    /// The list of a held 0x5C or an aura, which it holds as its children.
    #[must_use]
    pub fn held_list(&self) -> Option<&ApplyEffects> {
        match self {
            Self::Apply(list) | Self::Aura(Aura { list, .. }) if list.held => Some(list),
            _ => None,
        }
    }
}

/// The 0x7D8 (s1; FACT `FUN_1405df1a0`, `FUN_1405df250`, role 0 alone): its start sets its
/// holder's energy to (int) `start` and its end to (int) `end`, each through the energy set,
/// whatever their sign; with `most` at 0 or more the integer maximum is capped at it while held
/// (FACT `FUN_1408c2400`, `FUN_1408c0f00`), which no install 0x7D8 sets, so such a one is unread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetEnergy {
    /// Field 0 (default −1).
    pub start: f32,
    /// Field 3 (default −1).
    pub end: f32,
    /// Field 4 (default −1).
    pub most: i64,
}

impl SetEnergy {
    /// The energy its start sets, `start` cast as the exe casts it.
    #[must_use]
    pub fn at_start(&self) -> i32 {
        self.start as i32
    }

    /// The energy its end sets, `end` cast so.
    #[must_use]
    pub fn at_end(&self) -> i32 {
        self.end as i32
    }
}

/// The 0x240 (s1; FACT `FUN_140600970`, `FUN_140600b60`, `FUN_140600ae0`): a
/// held 0x5C of its f0 to f3 whose CanApply refuses a new copy beside a held one of its prefab, and
/// which ends when its source goes. Its f4 is not read as blocks (every install aura holds 1), nor
/// f1 (all 1) or f5: its reach is the 0x108 that applied it.
#[derive(Debug, Clone, PartialEq)]
pub struct Aura {
    /// Fields 0, 2 (default false: held, ours; the 0x5C's is true) and 3 (default true).
    pub list: ApplyEffects,
    /// Field 6: only a copy from the same caster refuses one; else any copy.
    pub one_per_caster: bool,
    /// Field 7: its timed end waits while its source lives.
    pub keeps_with_source: bool,
}

impl Aura {
    /// Whether it holds what the engine does not run (ours): f7, or f2, an aura gone at its start.
    #[must_use]
    pub fn unread(&self) -> bool {
        self.keeps_with_source || !self.list.held
    }
}

/// The 0x276 (s1; FACT `FUN_140734b00`, `FUN_1406f51d0`): while held, a
/// strike of its holder's item of slot type `slot_type` deals `hit` in place of its own, keeping
/// the item's damage type where `hit`'s is 4. Its hit's f16 and f20 are reached as every hit's.
#[derive(Debug, Clone, PartialEq)]
pub struct HitOverride {
    /// Field 3: the item's 0x82 slot type (−1 by default, no slot).
    pub slot_type: i64,
    /// Field 0.
    pub hit: DamageParameters,
}

/// The 0x296 (s1; FACT `FUN_1407a2840`, `FUN_1407a2780`, `FUN_1407a2ba0`): at
/// each tick it is held, its holder's brain takes the taunter as its target where that is a valid
/// one, or with a finder of its own, which runs about the taunter every second, each mind it found
/// takes the holder; at its end the holder's target is cleared. Without a finder it does nothing
/// on a player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Taunt {
    /// Field 3: who taunts, by the effect's 0x0C: [`Taunt::OWNER`], [`Taunt::PARENT`], 2 its
    /// source.
    pub taunter: i64,
}

impl Taunt {
    /// The taunter its caster, 0x0C f0 (the default).
    pub const OWNER: i64 = 0;
    /// The taunter its parent, 0x0C f1: on the install a minion's swing's alone, whose caster is
    /// the minion, which trvd takes (INFERRED).
    pub const PARENT: i64 = 1;
}

/// The 0x23E (s1; FACT `FUN_1406f3e80`, `FUN_1406f3910`): at
/// each tick it moves its holder, unless tagged [`Pull::IMMUNE`], toward its caster, 0x0C f0, by
/// min(d − `inner`, `speed` × clamp(age ÷ `ramp`, 0, 1) × dt) while `inner` ≤ d ≤ `outer`, d
/// between their positions, and with no caster it removes itself. On a player its client does it;
/// a mob's the authority moves. f7 to f10, f12 and f13 are a tether the clients draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pull {
    /// Field 2: how near it brings its holder.
    pub inner: f32,
    /// Field 3: how far it reaches.
    pub outer: f32,
    /// Field 4: its speed, in blocks a second.
    pub speed: f32,
    /// Field 5: the seconds it ramps up over.
    pub ramp: f32,
    /// Field 6: 0 toward its caster, 1 away, 2 down.
    pub mode: i64,
    /// Field 11: 3 moves a boat.
    pub path: i64,
}

impl Pull {
    /// The tag that keeps a holder still (FACT `FUN_1406f3e80`).
    pub const IMMUNE: &str = "nomagnetattract";

    /// Whether it pulls but toward its caster, or moves a boat: not run on a mob (ours).
    #[must_use]
    pub fn unread(&self) -> bool {
        self.mode != 0 || self.path == 3
    }
}

/// The 0x32C (s1; FACT `FUN_14069abc0`, `FUN_14069ae20`): each hit on its
/// holder not itself a share gives round(its amount × `health`) to the effect's caster, present
/// and alive, as a fresh hit through the caster's own damage apply, after the holder's
/// IncomingDamageMod and shields; no range check.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Redirect {
    /// Field 0: the share of a hit's health damage (1 by default).
    pub health: f32,
    /// Field 1: the share of its energy damage (1 by default).
    pub energy: f32,
}

impl Redirect {
    /// Whether it shares energy damage, which trvd has none of (ours): not run.
    #[must_use]
    pub fn unread(&self) -> bool {
        self.energy > 0.0
    }
}

/// The 0x260 (s1; FACT `FUN_1405f2e20`, `FUN_1405f2f70`): at
/// its start its receiver, where it holds [`FUEL_POOLS_COMPONENT`], gains `amount` of its pool of
/// `kind` through the clamped add; then its holder goes 0.001 s later with `removes`, else the
/// absorb alone ends. Its f3 and f4 are VFX the clients play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Absorb {
    /// Field 0: the amount, run above 0 alone.
    pub amount: f32,
    /// Field 1: the fuel type, run above 0 alone.
    pub kind: u32,
    /// Field 2: 1 `Parent`, the entity whose effect started the chain that applied it
    /// (`FUN_1406c22a0`); else 0 `Owner`, its holder's owner.
    pub to_parent: bool,
    /// Field 5 (default true): its holder is removed.
    pub removes: bool,
}

/// The 0x232 (s1; FACT `FUN_1406eceb0`): each hit its holder
/// deals that takes health heals the holder int(its damage × `health`), heal type 5, and with
/// `once` only the first, the leech spent until it ends, or with a `cooldown` until that has run
/// (OBSERVED, the delve mutator `player_vampirism`: once per 2 s); without, every one. Its f5 and
/// f6 are VFX the clients play, its f7 UNKNOWN.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leech {
    /// Field 3: the share of a hit's health damage it heals.
    pub health: f32,
    /// Field 4: the share of its energy damage it restores.
    pub energy: f32,
    /// Field 2 (default true): it heals once.
    pub once: bool,
    /// Its base's f9: a cooldown of its path that stops it while it runs (FACT).
    pub cooldown: f32,
}

impl Leech {
    /// Whether it holds what the engine does not run (ours): energy damage, which trvd has none
    /// of.
    #[must_use]
    pub fn unread(&self) -> bool {
        self.energy > 0.0
    }
}

/// The 0x226 (s1; FACT `FUN_140797330`, `FUN_140797040`): the authority picks
/// one entry by weight and applies it to the holder; no client draws.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RandomEffect {
    /// Field 0: each entry's effect ([`prefab_key`]) and weight.
    pub entries: Vec<(String, f32)>,
    /// Field 1 (default true): the entry goes on as a hit's effect does, by `FUN_1406c21c0`, cast by
    /// the holder's owner; false by `FUN_1406c2010` with the effect as its source (FACT).
    pub as_hit: bool,
    /// Field 2 (default true): handed on to that add (FACT; its meaning UNKNOWN).
    pub field_2: bool,
    /// A 0x2A6's s2 f0: an entry whose path its holder holds as an effect, a worn emblem's
    /// listener, weighs nothing (FACT `FUN_140797620` → `FUN_1406bf0c0`); false on a 0x226.
    pub unique: bool,
}

impl RandomEffect {
    /// Whether the engine runs all of it: only the 0x226s of the fields' defaults, which all the
    /// class abilities hold (FACT, the install: two NPC choosers and an event's polymorph differ).
    #[must_use]
    pub fn runs_all(&self) -> bool {
        self.as_hit && self.field_2
    }

    fn read(object: &Object<'_>) -> Self {
        let entries = objects(object, 0).map(|entry| {
            (
                entry.str(0).map(prefab_key).unwrap_or_default(),
                float(entry, 1).unwrap_or(0.0),
            )
        });
        Self {
            entries: entries.collect(),
            as_hit: boolean(object, 1, true),
            field_2: boolean(object, 2, true),
            unique: false,
        }
    }
}

/// The 0x1E0 (FACT `FUN_1406e7530`, `FUN_1406e7480`, `FUN_1406e75a0`): when its holder consumes an item of item type `item_type` and `on_consume`
/// is set, it applies `applies` in that call, unless its own cooldown, keyed by its own path, runs,
/// CanApply refuses the effect or a draw in [0, 1] passes `chance`; an apply that made an effect
/// starts that cooldown, one charge, with no strings. Every s2 field is read.
#[derive(Debug, Clone, PartialEq)]
pub struct UseTrigger {
    /// s1: what it applies.
    pub applies: Applies,
    /// s2 f0 (default 0): its own cooldown, in seconds.
    pub cooldown: f64,
    /// s2 f2 (default 1).
    pub chance: f32,
    /// s2 f3: it hears a consume (default false; every install 0x1E0 sets it).
    pub on_consume: bool,
    /// s2 f4 (default −1): the consumed item's item type, 0x82 f0 (7, the flask, on every emblem).
    pub item_type: i64,
}

/// The 0x2A2 (FACT `FUN_1407c91f0`, `FUN_1407c9420`, `FUN_1407c9560`): at an event of its player holder that s2 names, it applies `applies` to
/// it, unless its own cooldown, keyed by its own path, runs, CanApply refuses the effect or a draw
/// in [0, 1] passes `chance`; an apply that made an effect starts that cooldown, one charge, with
/// no strings, as the 0x1E0 ([`UseTrigger`]). The exe queues the holders an event names and
/// applies at its tick; where the events are raised was not found (its listener overrides no
/// handler, FACT). Every s2 field is read.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerEvent {
    /// s1: what it applies.
    pub applies: Applies,
    /// s2 f0: its holder's Magic Find triggering sets it off (INFERRED from the Conjurer's
    /// Crucible Vial's text, "when your magic find triggers"; `libretrv_world`'s Magic Find, once
    /// for each piece it raised).
    pub on_magic_find: bool,
    /// s2 f1: a dungeon its holder completes sets it off (INFERRED from the Quester's Vial's text,
    /// "when you complete a dungeon"; ours: a lair or dungeon whose clear pays the player,
    /// `libretrv_world`'s clear experience).
    pub on_dungeon_done: bool,
    /// s2 f2 (default 0): its own cooldown, in seconds.
    pub cooldown: f64,
    /// s2 f3 (default 1).
    pub chance: f32,
}

/// The 0x2A0 (s1; FACT `FUN_1406ed420`, `FUN_1406ed480`, `FUN_140733eb0`): while held it hears
/// each damage its holder takes, and unless the hit is a reflected one (the event's +0x8C) or its
/// attacker holds a tag of `spared_tags`, deals the
/// attacker `share` × the damage taken, truncated, as a hit of the holder's of the same damage
/// type, marked reflected (INFERRED: the flag the same +0x8C), and plays its two FX.
#[derive(Debug, Clone, PartialEq)]
pub struct Reflect {
    /// Field 2 (default 1): the share of the damage taken dealt back.
    pub share: f32,
    /// Field 3: an FX played on the holder at each reflect (INFERRED a sound or particle name).
    pub holder_fx: String,
    /// Field 4: an FX played on the attacker.
    pub attacker_fx: String,
    /// Field 5: the tags of the attackers it spares (FACT `FUN_1407a2200`, a test of the
    /// attacker's tags; INFERRED any of them, the chloromancer's thorns' `shadowtitan` and
    /// `delveBoss`).
    pub spared_tags: Vec<String>,
}

impl Reflect {
    /// Whether it holds what the engine does not run (ours): an FX, which trvd plays nowhere.
    #[must_use]
    pub fn unread(&self) -> bool {
        !(self.holder_fx.is_empty() && self.attacker_fx.is_empty())
    }
}

/// The 0x4E beside a 0x1D4 (server-only fields, FACT the schema): cubes
/// of a pickup item for each player near.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PickupDrop {
    /// Field 0 (default 10): how many for each player.
    pub count: u32,
    /// Field 5: the item ([`prefab_key`]), whose 0x1D8 applies to who takes it.
    pub item: String,
    /// Field 18: the sound its cubes carry.
    pub sound: String,
    /// Field 19: how near a player must stand, in blocks (the only reach-like field; INFERRED).
    pub reach: f32,
    /// Field 14: its cubes are for its caster's player alone (INFERRED: the
    /// `_personal` drops, OBSERVED 2 of 2 subclass candies).
    pub personal: bool,
    /// Field 25: a loot table of the server's, by name (a gearcraft leaf's
    /// `gearcrafting_crafted_<slot>_<class>` or `gearcrafting_vault_<slot>_<class>`; FACT values,
    /// INFERRED use).
    pub table: String,
    /// Field 26: a stat profile, by name (`GearcraftingPhysical`, `GearcraftingMagic`; FACT values,
    /// INFERRED use).
    pub stats: String,
    /// Field 27 (default `LootTable_Ring`): the item type's table, `LootTable_` and a `KItemType`
    /// name (`LootTable_Hat`, `LootTable_Weapon_Staff`; FACT values, INFERRED use).
    pub item_type: String,
    /// A field the engine does not run is off the urn's, f1, f15, f21, f23, f24 or f28, or it
    /// names no item.
    pub unread: bool,
}

impl PickupDrop {
    fn read(object: &Object<'_>) -> Self {
        let item = object.str(5).map(prefab_key).unwrap_or_default();
        Self {
            count: whole(object, 0).map_or(10, |count| u32::try_from(count).unwrap_or(0)),
            sound: text(object, 18),
            reach: LootSpec::read(object).reach,
            personal: boolean(object, 14, false),
            table: text(object, 25),
            stats: text(object, 26),
            item_type: object
                .str(27)
                .map_or_else(|| "LootTable_Ring".to_owned(), str::to_owned),
            unread: item.is_empty()
                || [1, 15, 21, 23, 24, 28]
                    .into_iter()
                    .any(|field| boolean(object, field, false)),
            item,
        }
    }
}

/// A 0x4E's gear rule, a chest's or a mob's (FACT the fields and values; INFERRED their reading).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LootSpec {
    /// Field 7: at 1 or more, how many gear pieces each player near gets (2 on a lair chest, 3 on
    /// a dungeon chest); under 1, the chance of one (0.15 on most mobs).
    pub count: f32,
    /// Field 8: the lowest rarity of its pieces, a `KItemRarity` (5, Relic, on the Shadow Tower
    /// vaults' loot items).
    pub floor: i64,
    /// Field 19: how near a player must stand to get its loot, in blocks (45 on most).
    pub reach: f32,
}

impl LootSpec {
    fn read(object: &Object<'_>) -> Self {
        Self {
            count: float(object, 7).unwrap_or(0.0),
            floor: whole(object, 8).unwrap_or(0),
            reach: float(object, 19).unwrap_or(0.0),
        }
    }
}

/// The 0x298 (s1; FACT `FUN_1406cf2d0`, `FUN_1407c1db0`): reason bits of a slot type's hide flags
/// in its holder's 0x84 f2, set at its start and the opposite at its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotHide {
    /// Field 2: the slot type.
    pub slot: i64,
    /// Field 3: the reason bits.
    pub reason: i64,
    /// Field 4: what its start sets them to.
    pub hides: bool,
}

/// The 0x216 (s0; FACT `FUN_1406cee90`, `FUN_1406ceee0`, xreads X5): its holder's hide, the slot
/// type of f0 with the reason bits of f1 set to f3 at its holder's birth and the opposite at its
/// removal, in its owner's flags with f2. Its f4, the same set again each tick, needs nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HolderHide {
    /// Fields 0, 1 and 3.
    pub hide: SlotHide,
    /// Field 2: its owner's flags, not its own.
    pub owners: bool,
}

impl HolderHide {
    fn read(object: &Object<'_>) -> Self {
        Self {
            hide: SlotHide {
                slot: whole(object, 0).unwrap_or(0),
                reason: whole(object, 1).unwrap_or(0),
                hides: boolean(object, 3, false),
            },
            owners: boolean(object, 2, false),
        }
    }
}

/// The slot types a polymorph with f5 hides, the hat and the face, and the reason bit it sets in
/// their 0x84 f2 elements (FACT, the start's `FUN_1407c1db0` calls at `0x14072b29d`).
pub const POLYMORPH_HIDES: ([i64; 2], i64) = ([4, 5], 2);

/// The slot type a polymorph with f17 hides, the weapon, and the reason bit it sets (FACT, the
/// start's `FUN_1407c1db0 (0x84, 0, 1, 0x20)`).
pub const POLYMORPH_WEAPON_HIDE: (i64, i64) = (0, 0x20);

/// The slot type a polymorph whose look has nowhere to hang a banner hides, the banner's
/// (`PVPBanner`), and the reason bit it sets, the weapon's ([`POLYMORPH_WEAPON_HIDE`]; ours): the
/// client hangs a banner's model at its holder's `AP_flag` and, on a skeleton without that bone,
/// leaves it at the model's origin, the feet (FACT `FUN_1407c0df0`, `FUN_14053afe0`). Every
/// player polymorph's skeleton has `AP_flag` (FACT, the install: the Dino Tamer's, the Dracolyte's,
/// the Lunar Lancer's), so no official start hides it (FACT `FUN_14072afc0` hides 4, 5 and 0).
pub const POLYMORPH_BANNER_HIDE: (i64, i64) = (33, 0x20);

/// The slot types whose running use leaves a polymorph past its duration to end; a use of any
/// other holds it, as its player's mount does (FACT `FUN_14072b8d0`, `FUN_140764c10`, which
/// flags these when the use's +0xD8 is set, INFERRED a class bar's use).
pub const POLYMORPH_FREE_USE_SLOTS: [i64; 11] = [1, 2, 3, 17, 18, 19, 23, 24, 39, 51, 52];

/// The 0x1AA (s1; FACT `FUN_14072afc0`, `FUN_14072b450`): while held,
/// its player wears this rig and animation set, its footsteps' kind, and with f5 its hat and face
/// hidden ([`POLYMORPH_HIDES`]); its end gives the class's back and ends the use in progress.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Polymorph {
    /// Field 1: the animation set, under `models/`.
    pub animations: String,
    /// Field 2: the skeleton its rig takes, under `models/` (FACT `FUN_14072afc0`,
    /// `FUN_14077df10`).
    pub skeleton: String,
    /// The skeleton of the worn skin's body it is dressed with: field 15 when set, else field 2
    /// (FACT `FUN_14077dc40`, `FUN_14073ee90`; the Lunar Lancer's form keeps the class's rig and
    /// wears its transform body).
    pub costume: String,
    /// Field 5: whether it hides the hat and the face.
    pub hides: bool,
    /// Field 8: the footsteps' kind, 0xB8 f0.
    pub footsteps: i64,
    /// The sounds of its steps, jumps and landings its player's 0xB8 f7 names while it holds; a
    /// copy's are its look's ([`Polymorph::copying`]), else none, its kind's generic ones.
    pub sounds: StepSounds,
    /// Field 16: the prefab whose look it copies, empty for none (a [`prefab_key`]); trvd sends
    /// it as the effect's s1 f16, so that an empty 0x1AA [`Polymorph::copying`] made copies too.
    pub look_of: String,
    /// Field 17: it hides the weapon too ([`POLYMORPH_WEAPON_HIDE`]).
    pub weapon_hidden: bool,
    /// Field 18: the parts its rig and 0x178 take in place of the skin's body; set by
    /// [`Polymorph::copying`] alone.
    pub parts: Vec<super::SkinPart>,
    /// Whether it hides its player's banner ([`POLYMORPH_BANNER_HIDE`]), its look having no
    /// `AP_flag` to hang it at; not a field of the exe's: set by a conveyance form's load alone
    /// (ours).
    pub banner_hidden: bool,
    /// Not run: an empty skeleton or set, f16 (a look copied from another prefab) set, f17 (the
    /// weapon hidden too) true, or f18 (parts of its own) listed, as the install has them.
    pub unread: bool,
}

impl Polymorph {
    fn read(s1: &Object<'_>) -> Self {
        let (animations, skeleton) = (text(s1, 1), text(s1, 2));
        let costume = Some(text(s1, 15)).filter(|key| !key.is_empty());
        let costume = costume.unwrap_or_else(|| skeleton.clone());
        let copies = !text(s1, 16).is_empty();
        let parts = s1.items(18).is_some_and(|parts| !parts.is_empty());
        let unread = animations.is_empty() || skeleton.is_empty() || copies || parts;
        Self {
            unread: unread || boolean(s1, 17, false),
            hides: boolean(s1, 5, false),
            footsteps: whole(s1, 8).unwrap_or(0),
            sounds: StepSounds::default(),
            animations,
            skeleton,
            costume,
            look_of: Some(text(s1, 16))
                .filter(|key| !key.is_empty())
                .map(|key| prefab_key(&key))
                .unwrap_or_default(),
            weapon_hidden: boolean(s1, 17, false),
            parts: Vec::new(),
            banner_hidden: false,
        }
    }

    /// The form an empty 0x1AA takes with `look_of` (a prefab key) as its f16, `template` the
    /// prefab there: its 0x52 f0 set, its rig's skeleton (no costume key) and parts, its 0xB8 f0
    /// (the schema's 1 without one) and f7's sounds (ours), with hat, face and weapon hidden (FACT `FUN_14072add0`, the
    /// copy the start makes on every copy of its holder); `None` for a template without a rig and
    /// a set.
    #[must_use]
    pub fn copying(look_of: &str, template: &Prefab) -> Option<Self> {
        let rig = template.rig.as_deref()?;
        if rig.skeleton.is_empty() || rig.set.is_empty() {
            return None;
        }
        Some(Self {
            animations: rig.set.clone(),
            skeleton: rig.skeleton.clone(),
            costume: rig.skeleton.clone(),
            hides: true,
            footsteps: rig.footsteps.unwrap_or(1),
            sounds: template.step_sounds.as_deref().cloned().unwrap_or_default(),
            look_of: prefab_key(look_of),
            weapon_hidden: true,
            parts: rig.parts.clone(),
            banner_hidden: false,
            unread: false,
        })
    }

    /// The slot types it hides while held, each with its reason bit.
    pub fn slot_hides(&self) -> impl Iterator<Item = SlotHide> + '_ {
        let (slots, reason) = POLYMORPH_HIDES;
        let slots = slots.into_iter().filter(|_| self.hides);
        let hides = slots.map(move |slot| SlotHide {
            slot,
            reason,
            hides: true,
        });
        let (slot, reason) = POLYMORPH_WEAPON_HIDE;
        let weapon = self.weapon_hidden.then_some(SlotHide {
            slot,
            reason,
            hides: true,
        });
        let (slot, reason) = POLYMORPH_BANNER_HIDE;
        let banner = self.banner_hidden.then_some(SlotHide {
            slot,
            reason,
            hides: true,
        });
        hides.chain(weapon).chain(banner)
    }
}

/// The tag that keeps its holder from a [`Drain`] (FACT `FUN_140674200`).
pub const NO_DRAIN: &str = "nodrain";

/// The 0x25E (s1; FACT `FUN_140674200`, `FUN_1406745d0`, `FUN_140674020`): at its start and
/// every f1 seconds on, unless its holder is tagged [`NO_DRAIN`], its holder loses f2 + f7 × its
/// most health, killed (`FUN_1408c0b30 (4, 7)`) when that would leave it under 1, and f3 + f8 ×
/// its whole most energy, into debt; before each, with f4 it ends at health under 1 (not read:
/// that is a dead minion), with f5 at energy under 1, taking nothing. Its four handlers are not
/// read (nothing sends them, INFERRED).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Drain {
    /// Field 1 (default 1): seconds between its ticks.
    pub period: f32,
    /// Field 2: health a tick.
    pub health: i64,
    /// Field 7: the share of its holder's most health a tick.
    pub health_share: f32,
    /// Fields 3 and 8: energy a tick, and the share of the most; field 5: it ends at no energy.
    pub energy: (i64, f32, bool),
}

impl Drain {
    fn read(s1: &Object<'_>) -> Self {
        Self {
            period: float(s1, 1).unwrap_or(1.0),
            health: whole(s1, 2).unwrap_or(0),
            health_share: float(s1, 7).unwrap_or(0.0),
            energy: (
                whole(s1, 3).unwrap_or(0),
                float(s1, 8).unwrap_or(0.0),
                boolean(s1, 5, false),
            ),
        }
    }

    /// Whether it takes health, which trvd takes of a minion or a body alone (ours: no
    /// listed chain drains a player's or a mob's health).
    #[must_use]
    pub fn takes_health(&self) -> bool {
        self.health != 0 || self.health_share != 0.0
    }

    /// Whether what it takes of health is a heal, its amount and share neither above 0, which
    /// any holder takes (plasma's heal of robots and milk's of mobs, FACT the install's
    /// `plasma_heal` and `milk_effect_npc`).
    #[must_use]
    pub fn heals(&self) -> bool {
        self.takes_health() && self.health <= 0 && self.health_share <= 0.0
    }

    /// Whether it takes energy, which a player alone has.
    #[must_use]
    pub fn takes_energy(&self) -> bool {
        self.energy.0 != 0 || self.energy.1 != 0.0
    }

    /// What a tick takes of a holder of `most` whole energy, truncated (FACT `FUN_140674200`).
    #[must_use]
    pub fn taken_energy(&self, most: i32) -> i32 {
        (self.energy.0 as f32 + most as f32 * self.energy.1) as i32
    }

    /// What a tick takes of a holder of `most` health.
    #[must_use]
    pub fn taken(&self, most: f64) -> f64 {
        let flat = self.health as f64;
        flat + f64::from(self.health_share) * most
    }
}

/// The 0x1C8 (s1; FACT `FUN_140734f40`, `FUN_1406c0560`): at its start, on the authority alone,
/// each held effect of its holder whose path is one of `effects` (compared without case) is
/// refreshed, restarting its clock; then it removes itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Renew {
    /// Field 0: the effects it restarts ([`prefab_key`]).
    pub effects: Vec<String>,
    /// Field 1: the match also takes its source (the solarion's alone; refused by
    /// [`super::Readiness`]).
    pub by_source: bool,
}

/// The 0x2F6 (s1; FACT `FUN_14069b650`): at its start, on the authority
/// alone, its holder's first held effect of each of `paths` and every one it holds carrying one of
/// `tags` end; then it removes itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Remove {
    /// Field 0: the effects it ends the first of ([`prefab_key`]).
    pub paths: Vec<String>,
    /// Field 1: the tags whose holders it ends.
    pub tags: Vec<String>,
}

/// The 0x12E (s1; FACT): it rebinds nothing, but
/// while held the 0x144 picker bound at its holder's slot type `picker` plays `plays`, the old value
/// kept in its f10 (`FUN_1407a1300`). The install's 13 write f8 19 (AbilitySwap2) or 23
/// (AbilitySwap3) and f9 17 (BasicAbility) or 1 (FACT, the install).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotSwap {
    /// Field 8: the slot type the picker plays.
    pub plays: i64,
    /// Field 9: the picker's slot type.
    pub picker: i64,
    /// Field 2: a begin of the item it plays gives the picker back and ends it (`FUN_1407a1490`).
    pub ends_at_begin: bool,
    /// Field 16 (default true): its expiry ends it mid-use; without, it waits until that item is
    /// not in use (`FUN_1407a15a0`), which trvd runs only beside f2.
    pub ends_mid_use: bool,
}

/// The 0x1CE (s1; FACT `FUN_1406dea80`, `FUN_1406deda0`, `FUN_1406ded30`): at its start and at
/// each change of its holder's pool of its type, the tiers whose level the change crosses go on.
/// The client draws its s1.f3 effects itself (FACT `FUN_1402514c0`).
#[derive(Debug, Clone, PartialEq)]
pub struct FuelTiers {
    /// Field 0: the fuel type.
    pub kind: u32,
    /// Field 1: each tier's level and its effects ([`prefab_key`]), in file order.
    pub tiers: Vec<(f32, Vec<String>)>,
    /// Field 2: each tier crossed goes on, and none comes off on a drop.
    pub cumulative: bool,
    /// Field 4: while one of its tiers is on, its holder begins nothing (the combat input's +0xF4
    /// bit 2).
    pub holds_begins: bool,
    /// Field 5 (default true): its end takes off what its tiers put on.
    pub ends_tiers: bool,
}

/// The 0x37E (s1; FACT exe.md §3.2, `FUN_1407ca680`, `FUN_1407cb120`): a list of effects for each
/// tier of its holder's own 0x37C f0, by index. At its activation and at each change of that tier
/// from old to new, each tier `i` it lists goes on or comes off: a lower one (f2 0) holds only the
/// current tier's (`i == new` on, else off where `i < new`, or `i ≤ old`), an upper one (f2 1)
/// every tier up to the current (`i ≤ new` on where `i > old`, `i > new` off where `i ≤ old`). Its
/// f0, the zone effects (ZoneEffectInfo), and f3 are not read: the battery's managers hold f0
/// empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TierManager {
    /// Field 1: each tier's effects ([`prefab_key`]), each entry's f0, by tier from 0.
    pub tiers: Vec<Vec<String>>,
    /// Field 2: the upper kind, cumulative.
    pub cumulative: bool,
}

impl TierManager {
    fn read(s1: &Object<'_>) -> Self {
        Self {
            tiers: objects(s1, 1).map(|tier| paths(tier, 0)).collect(),
            cumulative: boolean(s1, 2, false),
        }
    }

    /// Whether tier `index` goes on at a change from `old` to `new` (the type's docs).
    #[must_use]
    pub fn puts_on(&self, index: i64, (old, new): (i64, i64)) -> bool {
        if self.cumulative {
            index <= new && index > old
        } else {
            index == new
        }
    }

    /// Whether tier `index` comes off at a change from `old` to `new`.
    #[must_use]
    pub fn takes_off(&self, index: i64, (old, new): (i64, i64)) -> bool {
        if index > new {
            index <= old
        } else {
            !self.cumulative && index < new
        }
    }
}

/// The 0x20E (FACT `FUN_1406e0480`, `FUN_1406e01a0`): on its
/// holder's own pool of `kind`, each upgrade whose level the pool reaches applies once and stays
/// while its holder lives, on the authority alone. f2, the start level, is 0 in every install
/// prefab and not read; an upgrade's skin f2 and its sounds and VFX f4 to f6 every client plays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FuelUpgrades {
    /// Field 0: the fuel type.
    pub kind: u32,
    /// Field 1: the upgrades, in file order.
    pub upgrades: Vec<FuelUpgrade>,
}

/// One upgrade of a [`FuelUpgrades`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FuelUpgrade {
    /// Field 0: the pool's level at which it applies.
    pub level: f32,
    /// Field 1's f0: the mods it puts on its holder's sheet, its holder their source.
    pub mods: Vec<Modifier>,
    /// Field 3: the effects it applies to its holder, cast by it ([`prefab_key`]).
    pub effects: Vec<String>,
    /// Field 7 when 0 or more: its holder's brain's action time from then on, in seconds.
    pub action_time: Option<f32>,
}

impl FuelUpgrades {
    fn read(object: &Object<'_>) -> Self {
        let upgrades = objects(object, 1).map(|upgrade| FuelUpgrade {
            level: float(upgrade, 0).unwrap_or(0.0),
            mods: (upgrade.get(1).and_then(Value::as_object))
                .map(|group| Modifier::read_list(group, 0))
                .unwrap_or_default(),
            effects: paths(upgrade, 3),
            action_time: float(upgrade, 7).filter(|time| *time >= 0.0),
        });
        Self {
            kind: whole(object, 0)
                .and_then(|kind| u32::try_from(kind).ok())
                .unwrap_or(0),
            upgrades: upgrades.collect(),
        }
    }

    /// The effects its upgrades apply.
    pub fn effects(&self) -> impl Iterator<Item = &str> {
        let effects = self.upgrades.iter().flat_map(|upgrade| &upgrade.effects);
        effects.map(String::as_str)
    }
}

/// The slot types a 0x22C with no list reaches: the exe walks the items bound at 0 to 52 (FACT),
/// and slot 0's weapon cools nothing, while 0 or −1 on an item's use is a bag item's, never bound.
const BOUND_SLOT_TYPES: std::ops::Range<i64> = 1..53;

/// The 0x22C (s1; FACT `FUN_1406f7ca0`, `FUN_1406f78e0`): what its holder's items of some slot
/// types lose off their running cooldowns ([`CooldownChange::covers`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CooldownChange {
    /// Field 2: the seconds it adds to what remains.
    pub add: f32,
    /// Field 3 (default 1): what it then multiplies that by.
    pub multiply: f32,
    /// Field 4: the slot types it changes; empty for all of them but `except`'s.
    pub slots: Vec<i64>,
    /// Field 5: the result may pass the cooldown's duration and lengthen it (`FUN_14065c900`),
    /// else it stops there (`FUN_14065c880`).
    pub may_lengthen: bool,
    /// Field 6: the slot types an empty `slots` leaves alone.
    pub except: Vec<i64>,
}

impl CooldownChange {
    /// Whether it changes an item of `slot_type`: with empty `slots`, of the bound slot types the
    /// exe walks, so none of a bag item's.
    #[must_use]
    pub fn covers(&self, slot_type: i64) -> bool {
        if self.slots.is_empty() {
            BOUND_SLOT_TYPES.contains(&slot_type) && !self.except.contains(&slot_type)
        } else {
            self.slots.contains(&slot_type)
        }
    }
}

/// The slot types a 0x322 with no list reaches (FACT `FUN_14079c9f0`).
const ALL_SLOT_TYPES: std::ops::Range<i64> = 0..53;

/// The 0x322 (s1; FACT `FUN_14079c9f0`, `FUN_14079c840`, `FUN_14065ccf0`): at its start, each
/// item its holder's bar binds at its slot types that is not cooling down starts a cooldown of
/// `seconds` with one charge, silent under the item's tag `silentcooldown`. The exe cuts one
/// that is cooling to at most `seconds` (`FUN_14065c880`), which trvd leaves alone (ours).
#[derive(Debug, Clone, PartialEq)]
pub struct SlotCooldown {
    /// Field 0.
    pub seconds: f32,
    /// Field 1: the slot types; empty for 0 to 52.
    pub slots: Vec<i64>,
}

impl SlotCooldown {
    /// The slot types it starts, in the exe's order.
    #[must_use]
    pub fn slot_types(&self) -> Vec<i64> {
        if self.slots.is_empty() {
            ALL_SLOT_TYPES.collect()
        } else {
            self.slots.clone()
        }
    }
}

/// The 0x3E6 (s1; FACT `FUN_1407b4a10`, `FUN_1407b4db0`, `FUN_1407b50f0`, `FUN_1407b5140`):
/// at its start and at each change of the item its holder wears at `slot_type`, that item's
/// modifiers of each entry's `from` stat are copied to its `to` stat, and in mode 0 cancelled on
/// `from`; its end takes them away.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transmute {
    /// Field 1: the slot type of the item (0 the weapon).
    pub slot_type: i64,
    /// Field 0: the entries.
    pub entries: Vec<Transmutation>,
}

/// One entry of a [`Transmute`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Transmutation {
    /// Field 0: the stat the copies become.
    pub to: i64,
    /// Field 1: the stat they are taken from.
    pub from: i64,
    /// Field 2: 0 cancels the copies on `from` too, 1 only copies.
    pub mode: i64,
}

/// The 0x224 (FACT `FUN_1406cc050`, `FUN_1406cbea0`): while the holder's active class is
/// [`EquipmentAbility::class`], the item it binds at slot type `weapon_slot` sets the 0x144 of the
/// item at `picker_slot` to the first variant listed for its item type. No weapon or no match
/// leaves the picker as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EquipmentAbility {
    /// Field 0: the picker's slot type.
    pub picker_slot: i64,
    /// Field 1: the slot type of the weapon.
    pub weapon_slot: i64,
    /// Field 2: each item type with the slot type of its variant.
    pub variants: Vec<(i64, i64)>,
    /// Field 3: the class's wire number.
    pub class: i64,
}

impl EquipmentAbility {
    /// The slot type a weapon of `item_type` plays, when one is listed.
    #[must_use]
    pub fn variant(&self, item_type: i64) -> Option<i64> {
        let found = self
            .variants
            .iter()
            .find(|(listed, _)| *listed == item_type);
        found.map(|(_, slot)| *slot)
    }
}

/// The stat modifiers of 0x110 and 0x106 (s1).
#[derive(Debug, Clone, PartialEq)]
pub struct StatEffect {
    /// Field 4's `ModDataGroup` f0: the modifiers it adds to the holder's stats (OBSERVED, the
    /// note's section 3.6: in its 0x0E f1, labelled).
    pub modifiers: Vec<Modifier>,
    /// Field 9: the modifiers' source is the holder, not the effect (FACT `FUN_1408f1fe0`, the
    /// note's section 3.6).
    pub holder_is_source: bool,
}

impl StatEffect {
    fn read(object: &Object<'_>) -> Self {
        Self::read_group(object, 4)
    }

    /// Its modifiers from the `ModDataGroup` at `field`: 0x110's f4, 0x230's f3.
    fn read_group(object: &Object<'_>, field: u64) -> Self {
        Self {
            modifiers: object
                .get(field)
                .and_then(Value::as_object)
                .map(|group| Modifier::read_list(group, 0))
                .unwrap_or_default(),
            holder_is_source: boolean(object, 9, false),
        }
    }
}

/// The shield of 0x106 (s2; FACT `FUN_14078c120`, `FUN_14078b910`, `FUN_14078bbb0`,
/// `FUN_14078b690`, the note's section 4.4), each field at the schema's default when left out. It
/// acts on a hit whose `DamageParameters` f24 is false and whose flags lack bit 2.
#[derive(Debug, Clone, PartialEq)]
pub struct Shield {
    /// Field 1 (default −1): the hits it clamps before it stops; negative for no limit (FACT
    /// `FUN_14078bbb0` returns at once when it is 0 or more and the hits counted have reached it).
    pub uses: i64,
    /// Field 3 (default −1): the least share of the holder's maximum health a hit must take to be
    /// clamped; negative, no hit is clamped (FACT `FUN_14078bbb0` clamps only when it is 0 or
    /// more).
    pub threshold: f32,
    /// Field 6: the tag filter a clamped hit must pass to be counted (FACT `FUN_14078b690`).
    pub field_6: String,
    /// Field 7 (default −1): FACT `FUN_14078bd40` sets s2.f9 to now + it at each clamp; INFERRED,
    /// the spacing of the hit sound (s2.f0).
    pub field_7: f32,
    /// Field 8 (default true): it goes after [`Shield::uses`] hits
    /// (iceward's false, it stays).
    pub consumed: bool,
    /// Field 11: a clamped hit's energy damage is zeroed too (FACT `FUN_14078bbb0`, the record's
    /// `+0x84`).
    pub field_11: bool,
    /// Field 12: the least damage a clamped hit keeps (FACT `FUN_14078bbb0`).
    pub clamp_min: f32,
    /// Field 13: the most damage a clamped hit keeps (FACT `FUN_14078bbb0`).
    pub clamp_max: f32,
    /// Field 14: above 0, the attacker must be farther than it (FACT `FUN_14078b910`).
    pub min_distance: i64,
    /// Field 15: above 0, the attacker must be within it (FACT `FUN_14078b910`).
    pub max_distance: i64,
}

impl Shield {
    fn read(object: &Object<'_>) -> Self {
        Self {
            uses: whole(object, 1).unwrap_or(-1),
            threshold: float(object, 3).unwrap_or(-1.0),
            field_6: text(object, 6),
            field_7: float(object, 7).unwrap_or(-1.0),
            consumed: boolean(object, 8, true),
            field_11: boolean(object, 11, false),
            clamp_min: float(object, 12).unwrap_or(0.0),
            clamp_max: float(object, 13).unwrap_or(0.0),
            min_distance: whole(object, 14).unwrap_or(0),
            max_distance: whole(object, 15).unwrap_or(0),
        }
    }
}

/// The damage modifier 0x20A (s1; FACT `FUN_1406f89d0`, `FUN_1406f88b0`, `FUN_140932060`), each
/// field at the schema's default when left out. Before a hit on its holder lands, one of a type it
/// lists, unless the hit's `DamageParameters` f24 is set, deals `damage` of itself and pushes
/// `push` of itself, its push's damage threshold (f27) 0.
#[derive(Debug, Clone, PartialEq)]
pub struct DamageModifier {
    /// Field 2 (default 1).
    pub damage: f32,
    /// Field 3 (default 1).
    pub push: f32,
    /// Field 4 (default 1): the push's floor's factor.
    pub push_floor: f32,
    /// Field 5 (default −1): above 0, it takes hits until they reach this share of its holder's
    /// most health, then goes.
    pub capacity: f32,
    /// Field 11 (default 1): the hit's energy damage's factor.
    pub energy: f32,
    /// Field 8's particles or field 9's sound: each hit it cuts sends `OnDamageModified` to every
    /// client, which plays them.
    pub shows: bool,
    /// Field 10 f0: the damage types it takes; empty, every one.
    pub types: Vec<i64>,
}

impl DamageModifier {
    fn read(object: &Object<'_>) -> Self {
        let vfx = object.get(8).and_then(Value::as_object);
        // f8.f0 the particle; f8.f1 its bone, which plays nothing alone.
        let particles = vfx.is_some_and(|vfx| !text(vfx, 0).is_empty());
        let types = object.get(10).and_then(Value::as_object);
        Self {
            damage: float(object, 2).unwrap_or(1.0),
            push: float(object, 3).unwrap_or(1.0),
            push_floor: float(object, 4).unwrap_or(1.0),
            capacity: float(object, 5).unwrap_or(-1.0),
            energy: float(object, 11).unwrap_or(1.0),
            shows: particles || !text(object, 9).is_empty(),
            types: types.map(|types| wholes(types, 0)).unwrap_or_default(),
        }
    }

    /// Whether it acts on a hit of `damage_type`.
    #[must_use]
    pub fn takes(&self, damage_type: i64) -> bool {
        self.types.is_empty() || self.types.contains(&damage_type)
    }
}

/// The shaped hit 0x2FE (s1; FACT `FUN_140668e50`): f0 its hit, f1 its finder, f2 its block
/// part, which wears the cells of its shape by f0's f31 (`FUN_1406688c0`).
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedHit {
    /// Field 0.
    pub hit: DamageParameters,
    /// Field 1.
    pub finder: Finder,
    /// Field 2: its block part; `None` for one not read, or with the `Shape`'s air (f2) or cap
    /// (f3) set (ours: no install part sets them).
    pub blocks: Option<super::BlockPart>,
}

/// The stun of 0x1E4 (s1). Whatever its fields, it blocks the holder's new begins (FACT
/// `FUN_14079dda0`, the combat input's `+0xF4`; the note's section 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stun {
    /// Field 2 (default true): it freezes the holder's animation and cancels nothing (FACT
    /// `FUN_14079dda0` → `FUN_140775ed0`, which has `FUN_1407786d0` set the animation's playback
    /// rate to 0; the note's sections 1.1 and 4.1).
    pub freezes_animation: bool,
    /// Field 3: a bool (UNKNOWN).
    pub field_3: bool,
}

/// The damage over time of 0x138 (s1; FACT `FUN_14066a110`, `FUN_140669e20`, `FUN_14066a210`).
#[derive(Debug, Clone, PartialEq)]
pub struct DamageOverTime {
    /// Field 1: the hit at the start.
    pub start: DamageParameters,
    /// Field 2: the hit at the end.
    pub end: DamageParameters,
    /// Field 3: the hit of every tick.
    pub tick: DamageParameters,
    /// Field 5 (default 1): seconds between ticks.
    pub interval: f64,
    /// Field 8's `ModDataGroup` f0: the modifiers it puts on its holder from its start to its end,
    /// on the authority alone (FACT `FUN_14066a110`, `FUN_14066a210`, `FUN_140871d30`).
    pub modifiers: Vec<Modifier>,
    /// Field 11: what each refresh adds to each hit's f12 and f32, a share of their values at its
    /// start (FACT `FUN_140669c90`).
    pub growth: f32,
    /// Field 13: it is refused outside a PvP world (INFERRED: the install's two holders are the
    /// `_pvp` twins of PvE ones).
    pub pvp_only: bool,
}

impl DamageOverTime {
    /// One more refresh of one of its three hits, `hit` at its start and `grown` by the refreshes
    /// so far: [`Self::growth`] × `hit`'s values added to `grown`'s f12, and to its f32 in float,
    /// truncated (FACT `FUN_140669c90`).
    #[must_use]
    pub fn grow(&self, hit: &DamageInfo, grown: &DamageInfo) -> DamageInfo {
        DamageInfo {
            factor: grown.factor + self.growth * hit.factor,
            flat: (hit.flat as f32 * self.growth + grown.flat as f32) as i64,
            ..*grown
        }
    }
}

/// The effects 0x5C applies (s1; FACT `FUN_140792c10`, `FUN_140792900`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApplyEffects {
    /// Field 0: the effects it applies, in order.
    pub effects: Vec<String>,
    /// Field 7: a held one ends when a child of one of these paths ends (FACT).
    pub field_7: Vec<String>,
    /// Not field 2 (default true, gone once it applied): it is held, as any effect.
    pub held: bool,
    /// Field 3: its end removes its children, the effects it applied.
    pub ends_children: bool,
    /// Field 4: its list goes on its holder's owner (the 0x0C owner), not its holder, and on
    /// nothing when the holder has none (FACT `FUN_140792a30`, `FUN_1408d9450`).
    pub to_owner: bool,
    /// Field 6: it ends once its holder begins an item without the tag `nointeractiondespawn`
    /// (FACT `FUN_140793400`).
    pub ends_at_begin: bool,
    /// Field 10: how many seconds after its add it applies its list (FACT `FUN_140792c10`), or at
    /// its end if that comes first: the official server applied the World Ender's at its base's
    /// end, 1 s, not this 1.5 (OBSERVED 103-463 capture, 3 of 3).
    pub delay: f64,
    /// Its base's HUD icon, s0 f16: a held one with an icon is told (INFERRED: Empowered Growth's
    /// is, the gatling's full spawner without one is not).
    pub icon: String,
}

/// The periodic self-apply of 0x13C (FACT `FUN_140705870`, `FUN_140705690`).
#[derive(Debug, Clone, PartialEq)]
pub struct Periodic {
    /// s1: what it applies to its holder.
    pub applies: Applies,
    /// s2 f0 (default 10): seconds between applies.
    pub period: f32,
    /// s2 f1 (default false): active whatever its holder; else a holder with a brain is active only
    /// in its brain state 2.
    pub always: bool,
    /// s2 f2 (default false): the first apply at once, else after one period.
    pub at_once: bool,
}

/// The scale by health of 0x2BC (FACT `FUN_14072cfe0`, `FUN_14072cf00`): its
/// holder's health share, mapped from `share` onto `scale`, is the factor of its drawn size.
#[derive(Debug, Clone, PartialEq)]
pub struct GrowthScale {
    /// s2 f0: the factors at the two ends.
    pub scale: [f32; 2],
    /// s2 f1: the health shares at the two ends.
    pub share: [f32; 2],
    /// s1 f3 (default 1): the factor it starts at.
    pub factor: f32,
}

/// The played animation 0x2BA's s1 (FACT `FUN_1405fba90`); f1, the graph's layer, is not read
/// ([`super::CreatureKeys`] finds the state under `Ability` first), nor f4, mode 2's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayAnimation {
    /// Field 0: how it plays, [`GRAPH_MODE`] its node in the holder's animation graph.
    pub mode: i64,
    /// Field 2: the node, a state of the holder's animation set.
    pub state: String,
}

/// One entry of 0x122, which its start registers by its key (FACT `FUN_1405f38c0`): the effect a
/// key of its entity's animation applies to it on the authority ([`super::CreatureKeys`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextKey {
    /// Field 0: the animation's text event (`hit_begin`).
    pub key: String,
    /// Field 1: the effect ([`prefab_key`]).
    pub effect: String,
}

impl TextKey {
    /// The entries at f0 of `object`.
    fn read_list(object: &Object<'_>) -> Vec<Self> {
        objects(object, 0)
            .map(|entry| Self {
                key: text(entry, 0),
                effect: entry.str(1).map(prefab_key).unwrap_or_default(),
            })
            .collect()
    }
}

/// One entry of a 0x310's lists (FACT ctor `0x14062bea0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntry {
    /// Field 0: the effect ([`prefab_key`]).
    pub effect: String,
    /// Field 1: the block ids it matches.
    pub blocks: Vec<i64>,
    /// Field 2 (default true): what it applied ends when its list stops matching.
    pub tracked: bool,
}

impl BlockEntry {
    /// The entries at `number` of `object`.
    fn read_list(object: &Object<'_>, number: u64) -> Vec<Self> {
        objects(object, number)
            .map(|entry| Self {
                effect: entry.str(0).map(prefab_key).unwrap_or_default(),
                blocks: wholes(entry, 1),
                tracked: boolean(entry, 2, true),
            })
            .collect()
    }

    /// Whether the block id `id` matches: an empty list any but [`NO_BLOCK`], else one in it
    /// (FACT `FUN_14062c290`).
    #[must_use]
    pub fn matches(&self, id: u16) -> bool {
        if self.blocks.is_empty() {
            id != NO_BLOCK
        } else {
            self.blocks.contains(&i64::from(id))
        }
    }
}

/// What a 0x12C, a 0x108 or a 0x13C applies, their one s1 (FACT, its visitor `FUN_1406c1860`;
/// the schema gives 0x13C's s1 the same four fields, types, flags and
/// defaults).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Applies {
    /// Field 0: the effect.
    pub effect: String,
    /// Field 6 (default true): cast by its holder's owner, or by the holder without one (FACT
    /// `FUN_1406c22a0`); else by no one.
    pub by_holder: bool,
    /// Field 9: built with `transient`, so in map f1.
    pub transient: bool,
    /// Field 11: a 0x108's end removes what it applied.
    pub removed_at_end: bool,
}

impl Applies {
    fn read(object: &Object<'_>) -> Self {
        Self {
            effect: object.str(0).map(prefab_key).unwrap_or_default(),
            by_holder: boolean(object, 6, true),
            transient: boolean(object, 9, false),
            removed_at_end: boolean(object, 11, false),
        }
    }
}

/// The trigger's events the engine does not run, by field (FACT): all but
/// f0, f1, f2, f3, f8, f9, f10, f11, f13, f14, f15, f17, f26, f28, f32 and f35, f14's removal f21, run as
/// f20, and f33 and f34 as shares, and f37, a lethal hit its armor takes, which is never heard:
/// trvd gives no player armor (FACT `FUN_1408bfb90`).
const UNRUN_EVENTS: [u64; 5] = [12, 18, 36, 38, 39];

/// A jump's start, the one phase of 0x388's s2 f0 that fires (FACT, its names `0x1413576c0`).
pub const JUMP_STARTED: i64 = 0;

/// How near f9's death must be, in blocks, 3D (FACT `FUN_140655a20`: distance² under 400).
pub const NEAR_DEATH_REACH: f32 = 20.0;

/// The combat-event trigger of 0x12C (s2; FACT `FUN_140655ec0`, `FUN_140654cb0`),
/// each field at the schema's default when left out.
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    /// s1: what it applies.
    pub applies: Applies,
    /// Field 0: a hit of at least 1 its holder lives through, but a spike's (FACT `FUN_1406554e0`).
    pub on_taken: bool,
    /// Field 8: such a hit whose attacker has a brain, a mob or a minion, a bullet's its owner one
    /// step up (FACT `FUN_1406554e0`, `FUN_1408d9450`).
    pub on_taken_by_brain: bool,
    /// Field 1: its holder deals damage.
    pub on_dealt: bool,
    /// Field 2: its holder dies (FACT `FUN_14066c0c0`, the killing hit).
    pub on_death: bool,
    /// Field 13: its holder deals a critical hit (FACT).
    pub on_critical: bool,
    /// Field 9: a creature hostile to its holder dies within [`NEAR_DEATH_REACH`] of it, whoever
    /// killed it (FACT `FUN_140655a20`).
    pub on_near_death: bool,
    /// Field 32: a creature of its holder's side dies within [`NEAR_DEATH_REACH`] of it, its
    /// holder included (FACT `FUN_140655a20`, gap-1-11 §3; OBSERVED the delve berserkers: a
    /// player's decoy dying near one never fired it).
    pub on_ally_death: bool,
    /// Field 11: its holder, a creature, takes a target where it held none (INFERRED: the delve
    /// summoners' `_onaggro` triggers spawned 0.08 s after 0x56 f8 went from 0 to a target,
    /// gap-2-10 §3).
    pub on_aggro: bool,
    /// Field 17: its holder kills an entity with a brain, a mob: the killing hit's dealer is the
    /// holder itself, at any distance, so a kill by its bullet, blast or damage over time but not
    /// by its minion's own swing (FACT `FUN_140655a20`, killer == +0x40 and the dead's index 0x2B;
    /// INFERRED for minions from `FUN_14076e410`).
    pub on_kill: bool,
    /// Field 3: a hit takes its holder's health from above f7 × its most to at or below it, the
    /// holder living (FACT `FUN_1406554e0`).
    pub on_fell: bool,
    /// Field 35: a hit of at least 1 its holder lives through, as f0's, that leaves its health, as
    /// an int64, at or below f7 × its integer most, as an int64: every such hit while it stays
    /// low, no crossing needed (that is f3), f4 spacing the fires (FACT `FUN_1406554e0`, +0x4C8;
    /// OBSERVED: the hub-world golden's four `CooldownComplete` of the Knight's defense tier 1,
    /// each about 23.9 s after its fire, one fire 0.4 s after one). A death save's hit, which
    /// leaves it at 1, is heard too (INFERRED, as f3).
    pub on_low: bool,
    /// Field 25: f0, f3, f8 and f35 hear no effect's hit (FACT `FUN_1406554e0`, its flag 1).
    pub fell_unheard_effects: bool,
    /// Field 10: a lethal hit leaves its holder at 1, by the death save (FACT `FUN_1408c2750`).
    pub on_saved: bool,
    /// Field 28: a hit it deals leaves its victim's health, as an int64, above 0 and at or below
    /// f7 × its most, as an int64 (FACT `FUN_140655720`; the health after the hit, FACT
    /// `FUN_1408bfb90`: the gunslinger's xchecks X3). No install trigger holds f1 and f28 both.
    pub on_low_victim: bool,
    /// Field 26: a hit it deals whose damage type, a type 4 already its dealer's class's, is f27's,
    /// 0 physical, 1 spell (FACT `FUN_140655720`, +0xA8 f26, +0x738 f27; `FUN_140765e60`). `None`
    /// without f26, or with f27 at its default −1, a type the exe lets no listener hear (FACT
    /// `FUN_1408bfb90`), though trvd lands such hits.
    pub on_dealt_type: Option<i64>,
    /// Field 16: the tag a hit event's hit must carry (f0, f1, f8, f13, f26, f28, f35); empty for
    /// any. Never read on a death (FACT: its test sits in the hit gate `FUN_1406551e0` alone). On
    /// f3 alone it is unread, as trvd's crossing carries no hit tags.
    pub dealt_tag: String,
    /// Field 30: the tags none of which such a hit may carry, read where f16 is (FACT
    /// `FUN_140654fe0`, `FUN_1406551e0`), so never on a death either.
    pub blocked_tags: Vec<String>,
    /// Field 22: the tag the event's entity must hold, among its own prefab tags or a held
    /// effect's, when the event is heard: the victim of a dealt hit, the holder of a taken or
    /// crossing one, the dead of f9's or f17's death (FACT `FUN_1406551e0`, `FUN_140655a20`,
    /// `FUN_1407a2350`); empty for any. Unread beside an event of another listener, f2, f10, f14,
    /// f15, f33 or f34, which no install trigger has.
    pub dead_tag: String,
    /// Field 15: a heal takes its holder's health from below f7 × its most to at least that.
    pub on_healed: bool,
    /// Field 7 (default 0): that share.
    pub health_share: f64,
    /// Field 14 (default −1): the slot type whose item its holder begins.
    pub on_begin: i64,
    /// Field 20: what it applied ends at any end of its holder's use of that item, as the 0x6A
    /// end calls its listener slots 4 and 5 at each (FACT `FUN_1407647e0`, `FUN_140654e70`); so
    /// with f21, the removal at the item's end (FACT).
    pub removes_at_end: bool,
    /// Field 33 (default −1): at 0 or more, a set of its player holder's whole energy fires it
    /// when the new share of the integer maximum is at or below it (FACT `FUN_140655980`,
    /// `FUN_1408c2030`).
    pub energy_at_most: Option<f32>,
    /// Field 34 (default −1): at 0 or more, the same when the share is at or above it.
    pub energy_at_least: Option<f32>,
    /// Field 5 (default 1): the chance, which a draw in [0, 1) must not pass.
    pub chance: f64,
    /// Field 4 (default 0): its holder's cooldown in seconds, keyed by the effect's path.
    pub cooldown: f64,
    /// Field 23 (default 1): it fires on every Nth of its events, N this, counted on the held
    /// trigger from its add (FACT `FUN_1406561e0`; its counter f24 is 0 on every install 0x12C).
    pub every: u32,
    /// Field 6 (default true): the effect goes on its holder, else on the event's other side,
    /// the victim of a hit, the healer of a heal.
    pub on_holder: bool,
    /// Its fields set away from their defaults that the engine does not run: every other event,
    /// an f23 below 1, the tag gate f22 beside an event of another listener, and f16 or f30
    /// whose one hit event is f3.
    pub unread: Vec<u64>,
}

impl Trigger {
    fn read(s1: &Object<'_>, s2: &Object<'_>) -> Self {
        let mut unread: Vec<u64> = UNRUN_EVENTS
            .into_iter()
            .filter(|&field| boolean(s2, field, false))
            .collect();
        let every = whole(s2, 23).unwrap_or(1);
        let set = [
            (31, whole(s2, 31).unwrap_or(-1) >= 0),
            (23, every < 1),
            (22, !text(s2, 22).is_empty()),
        ];
        unread.extend(
            set.into_iter()
                .filter_map(|(field, set)| set.then_some(field)),
        );
        let mut trigger = Self {
            applies: Applies::read(s1),
            on_taken: boolean(s2, 0, false),
            on_taken_by_brain: boolean(s2, 8, false),
            on_dealt: boolean(s2, 1, false),
            on_death: boolean(s2, 2, false),
            on_critical: boolean(s2, 13, false),
            on_near_death: boolean(s2, 9, false),
            on_ally_death: boolean(s2, 32, false),
            on_aggro: boolean(s2, 11, false),
            on_kill: boolean(s2, 17, false),
            on_fell: boolean(s2, 3, false),
            on_low: boolean(s2, 35, false),
            fell_unheard_effects: boolean(s2, 25, false),
            on_saved: boolean(s2, 10, false),
            on_low_victim: boolean(s2, 28, false),
            on_dealt_type: whole(s2, 27).filter(|&kind| boolean(s2, 26, false) && kind != -1),
            dealt_tag: text(s2, 16),
            blocked_tags: strings(s2, 30),
            dead_tag: text(s2, 22),
            on_healed: boolean(s2, 15, false),
            health_share: double(s2, 7).unwrap_or(0.0),
            on_begin: whole(s2, 14).unwrap_or(-1),
            removes_at_end: boolean(s2, 20, false) || boolean(s2, 21, false),
            energy_at_most: float(s2, 33).filter(|share| *share >= 0.0),
            energy_at_least: float(s2, 34).filter(|share| *share >= 0.0),
            chance: double(s2, 5).unwrap_or(1.0),
            cooldown: double(s2, 4).unwrap_or(0.0),
            every: u32::try_from(every).unwrap_or(1),
            on_holder: boolean(s2, 6, true),
            unread,
        };
        if !trigger.gates_beside_others() {
            trigger.unread.retain(|&field| field != 22);
        }
        // trvd's crossing (f3) carries no hit tags.
        if trigger.on_fell && !trigger.hears_tagged_hits() {
            let tags = [
                (16, !trigger.dealt_tag.is_empty()),
                (30, !trigger.blocked_tags.is_empty()),
            ];
            let tags = tags
                .into_iter()
                .filter_map(|(field, set)| set.then_some(field));
            trigger.unread.extend(tags);
        }
        trigger
    }

    /// Whether it hears an event of a listener other than the hit and death ones, whose gates
    /// the exe reads elsewhere (f22's doc).
    fn gates_beside_others(&self) -> bool {
        self.on_death
            || self.on_saved
            || self.on_begin != -1
            || self.on_healed
            || self.energy_at_most.is_some()
            || self.energy_at_least.is_some()
    }

    /// Whether it hears a hit event but f3, whose hit carries its tags in trvd.
    fn hears_tagged_hits(&self) -> bool {
        self.on_taken
            || self.on_taken_by_brain
            || self.on_dealt
            || self.on_critical
            || self.on_low_victim
            || self.on_dealt_type.is_some()
            || self.on_low
    }
}

/// The periodic spawner of 0x108 (s2; FACT `FUN_1405fcc90`, `FUN_1405fc500`).
/// Its targets are its own prefab's finder's ([`Prefab::finder`]), or without one the hostiles
/// in its own shape, f2 (FACT `FUN_1405fc160`, `FUN_1406c2360`).
#[derive(Debug, Clone, PartialEq)]
pub struct Pulse {
    /// s1: what it applies to each target.
    pub applies: Applies,
    /// Field 1 (default 1): seconds between fires.
    pub period: f64,
    /// Field 2: its own shape, about its holder.
    pub shape: Option<MeleeShape>,
    /// Field 0: the bone that shape sits at, posed as its holder plays ([`Pulse::sits_aside`]).
    pub bone: String,
    /// Field 7: where that shape sits from the bone, in world axes (FACT `FUN_1405fc160`).
    pub offset: [f32; 3],
    /// Field 3: it applies to its holder instead, once, when it found any.
    pub at_holder: bool,
    /// Field 4: its finder keeps its holder among the candidates (FACT `FUN_1405fc500`, the byte
    /// +0xA38).
    pub keeps_holder: bool,
    /// Field 6 (default 0): seconds to its first fire; at its start when 0 or less.
    pub delay: f64,
}

impl Pulse {
    /// Whether its shape sits at a bone or an offset, which the engine runs on a mob alone, posed.
    #[must_use]
    pub fn sits_aside(&self) -> bool {
        self.offset != [0.0; 3] || !self.bone.is_empty()
    }
}

/// The intercept of 0x1B4 (s1). FACT `FUN_1406e6670`, its fire:
/// f3 makes it go after each fire, applied or not, and f6 catch only its own
/// caster's effects; the ice mage's counters (`iceshards_npc_intercept_*`) write both, its stun
/// immunity neither.
#[derive(Debug, Clone, PartialEq)]
pub struct Intercept {
    /// Field 2: the mode: 0, 1 and 5 catch an effect at its add, only 1 blocking it,
    /// and 2 at its removal from the holder (FACT `FUN_1406e6d30`).
    pub mode: i64,
    /// Field 3: the intercept goes after each fire.
    pub removes: bool,
    /// Field 6: it catches only the effects its own caster cast.
    pub own_caster: bool,
    /// Field 8: what it intercepts, and what each becomes.
    pub entries: Vec<InterceptEntry>,
    /// Field 9 (default true): the replacement has a caster, the intercept's; else none and no
    /// source (FACT `FUN_1406c20d0`). trvd reads it for mode 2's replacement alone.
    pub cast: bool,
    /// Field 10: with f9, the replacement takes the intercept's source too; else none (FACT
    /// `FUN_1406c22a0` with 0). trvd reads it for mode 2's replacement alone.
    pub sourced: bool,
}

impl Intercept {
    fn read(object: &Object<'_>) -> Self {
        Self {
            mode: whole(object, 2).unwrap_or(0),
            removes: boolean(object, 3, false),
            own_caster: boolean(object, 6, false),
            entries: objects(object, 8)
                .map(|entry| InterceptEntry {
                    into: entry.str(0).map(prefab_key).unwrap_or_default(),
                    intercepts: paths(entry, 1),
                })
                .collect(),
            cast: boolean(object, 9, true),
            sourced: boolean(object, 10, false),
        }
    }
}

/// One `KIntercept`: an effect an intercept catches, and what it becomes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InterceptEntry {
    /// Field 0: the effect applied in place of the caught one; empty to block it.
    pub into: String,
    /// Field 1: the effects it catches.
    pub intercepts: Vec<String>,
}

/// The prefabs 0x11A spawns (s1), each field at the schema's default when left out. FACT, the
/// install (the note's section 2.1): the ice mage's explosion spawners spawn at the holder
/// (`Basic`) with the stats of f17, and write f3, f9 and f12 true. FACT `FUN_1407954b0`'s help
/// texts by the visitor `FUN_140795a50`'s field numbers: f3 hands on the spawner's owner, f9 the
/// loot and f12 the spawner's team; `FUN_140795d90` copies f3, f12 and f17 into the spawned
/// entity's 0x146.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpawnPrefabs {
    /// Field 1: the spawn type (an enum).
    pub spawn_type: i64,
    /// Field 2: the rank.
    pub rank: i64,
    /// Field 15's class: where it spawns (`Basic` in the ice mage's, `RandomVelocity` in Mini
    /// Bloom's, `Ring` in a cyclone's).
    pub place: String,
    /// A `RandomVelocity` place's numbers, f15.f1; `None` for another place.
    pub random: Option<RandomVelocity>,
    /// A `Ring` place's numbers, f15.f1; `None` for another place.
    pub ring: Option<Ring>,
    /// An `Arc` place's numbers, f15.f1; `None` for another place.
    pub arc: Option<ArcPlace>,
    /// A `Basic` place's numbers, f15.f1.f1: where its spawns stand from the holder, unturned, the
    /// big pot's 8 up (FACT `FUN_14086bfc0`).
    pub offset: [f32; 3],
    /// A `Bone` place's bone, f15.f1.f0: its spawns stand where the bone stands in the holder's
    /// playing animation (FACT `FUN_14086c100`); a `ThrowTarget` place's f7, else its holder's
    /// throw bone (FACT `FUN_14086cc20`, `FUN_140765830`); `None` for another place.
    pub bone: Option<String>,
    /// A `Bone` place's launch, when its f15.f1.f1.f0 is not 0, a `RandomInRadius` place's,
    /// f15.f1.f3, or a `Basic` place's start velocity, its f15.f1.f0 when not 0, at its factor 1
    /// and turned by its holder's rotation alone (FACT `FUN_14086bfc0` writes it, turned by the
    /// holder's quaternion with `FUN_14010e010`, at +0x10 of the place record, the slot
    /// `FUN_14086c470` fills with a launch; the boom run read it as a rotation, wrongly).
    pub launch: Option<BoneLaunch>,
    /// A `RandomInRadius` place's scatter; `None` for another place.
    pub scatter: Option<Box<Scatter>>,
    /// A `ThrowTarget` place's numbers; `None` for another place.
    pub throw: Option<Box<ThrowTarget>>,
    /// A `Target` place's numbers; `None` for another place.
    pub target: Option<Box<TargetPlace>>,
    /// Field 8: how many seconds its spawns stand until they are removed, `None` for a negative
    /// one, never (FACT, the editor text of `FUN_1407954b0`).
    pub lasts: Option<f64>,
    /// Field 11: how many seconds its spawns are invincible from their birth (FACT, the same text).
    pub invincible: f64,
    /// Field 16: the prefabs it spawns.
    pub prefabs: Vec<String>,
    /// Field 17: the stats the spawned prefabs take from the caster.
    pub stats: Vec<i64>,
    /// Field 14: a list of prefabs (UNKNOWN).
    pub field_14: Vec<String>,
    /// Field 18: the tags its spawns take (OBSERVED values `nokillcredit`, `noloot`, `noaffix`).
    pub tags: Vec<String>,
    /// The bools of fields 3, 9 and 12 (default true) and 13, 19 and 20 (default false), in that
    /// order. f20 refuses it outside a PvP world (FACT `FUN_1407951b0`). f3 hands on the owner,
    /// f9 the loot and f12 the team (FACT, the struct's docs); f13 adds the `clone` tag (FACT
    /// `FUN_140795d90`).
    pub flags: [bool; 6],
}

impl SpawnPrefabs {
    /// The 0x11A of section 1 `object`, its f16 to f20 there or, as the `Target` spawners keep
    /// them, in section 2 `tail` (FACT, the install).
    fn read(object: &Object<'_>, tail: &Object<'_>) -> Self {
        let tail = Some(object)
            .filter(|s1| s1.get(16).is_some())
            .unwrap_or(tail);
        let place = object.get(15).and_then(Value::as_object);
        let class = place.map(|place| text(place, 0)).unwrap_or_default();
        let numbers = place.and_then(|place| place.get(1)?.as_object());
        let random = numbers.filter(|_| class.eq_ignore_ascii_case(RANDOM_VELOCITY));
        let ring = numbers.filter(|_| class.eq_ignore_ascii_case(RING));
        let arc = numbers.filter(|_| class.eq_ignore_ascii_case(ARC));
        let basic = numbers.filter(|_| class.eq_ignore_ascii_case(BASIC));
        let bone = numbers.filter(|_| class.eq_ignore_ascii_case(BONE));
        let throw = numbers.filter(|_| class.eq_ignore_ascii_case(THROW_TARGET));
        let target = place.filter(|_| class.eq_ignore_ascii_case(TARGET));
        let scatter = numbers.filter(|_| class.eq_ignore_ascii_case(RANDOM_IN_RADIUS));
        let thrown_from = throw.map(|numbers| match text(numbers, 7) {
            from if from.is_empty() => super::THROW_BONE.to_owned(),
            from => from,
        });
        let launched = bone.map(|numbers| (numbers, 1));
        let launched = launched.or(scatter.map(|numbers| (numbers, 3)));
        let launch = launched.and_then(|(numbers, field)| {
            let ranges = numbers.get(field)?.as_object()?;
            let velocity = floats(ranges, 0, [0.0; 3]);
            (velocity != [0.0; 3]).then(|| BoneLaunch {
                velocity,
                factor: floats(ranges, 1, [1.0; 2]),
                yaw: floats(ranges, 2, [0.0; 2]),
                level: boolean(numbers, 2, false),
            })
        });
        let started = basic.map(|numbers| floats(numbers, 0, [0.0; 3]));
        let started = started.filter(|velocity| *velocity != [0.0; 3]);
        let launch = launch.or(started.map(|velocity| BoneLaunch {
            velocity,
            factor: [1.0; 2],
            yaw: [0.0; 2],
            level: false,
        }));
        Self {
            spawn_type: whole(object, 1).unwrap_or(0),
            rank: whole(object, 2).unwrap_or(0),
            place: class,
            random: random.map(RandomVelocity::read),
            ring: ring.map(Ring::read),
            arc: arc.map(ArcPlace::read),
            offset: basic.map_or([0.0; 3], |numbers| floats(numbers, 1, [0.0; 3])),
            bone: bone.map(|numbers| text(numbers, 0)).or(thrown_from),
            launch,
            throw: throw.map(|numbers| Box::new(ThrowTarget::read(numbers))),
            target: target.map(|place| Box::new(TargetPlace::read(place))),
            scatter: scatter.map(|numbers| Box::new(Scatter::read(numbers))),
            lasts: double(object, 8).filter(|secs| *secs >= 0.0),
            invincible: float(object, 11).map_or(0.0, f64::from),
            prefabs: paths(tail, 16),
            stats: wholes(tail, 17),
            field_14: paths(object, 14),
            tags: strings(tail, 18),
            flags: [
                boolean(object, 3, true),
                boolean(object, 9, true),
                boolean(object, 12, true),
                boolean(object, 13, false),
                boolean(tail, 19, false),
                boolean(tail, 20, false),
            ],
        }
    }
}

/// The 0x11A spawn type `NpcZone` (FACT: f1's enum, Entity, NpcRanked, NpcZone, in the editor text
/// of `FUN_1407954b0`): a creature it spawns is a zone mob. No player's chain holds one (FACT).
pub const NPC_ZONE: i64 = 2;

/// The spawn type `NpcRanked` (the same enum): a creature a mob's 0x146 bears of it is a mob of
/// its own too ([`Prefabs::reach_mob`]); a player's stays its minion.
pub const NPC_RANKED: i64 = 1;

/// The 0x11A place that spawns at its holder (FACT, the install: the ice mage's two explosion
/// spawners; `basic` in the big pot's, ASCII case ignored).
pub const BASIC: &str = "Basic";

/// The 0x11A place that throws its spawns (FACT, the install: Mini Bloom's seed).
pub const RANDOM_VELOCITY: &str = "RandomVelocity";

/// The 0x11A place at a bone of its holder (FACT, the class `bone`, `FUN_14086ba50`; the Titans'
/// spike and summon spawners).
pub const BONE: &str = "Bone";

/// A `Bone` place's launch, f15.f1.f1 (FACT `FUN_14086d570`): each spawn leaves at f0 times a
/// factor drawn in f1, turned by the bone's world rotation, or with [`BoneLaunch::level`] by its
/// heading's yaw alone, then by a yaw drawn in f2 about the world's up. A `Basic` place's start
/// velocity, f15.f1.f0, is one of factor 1 and yaw 0 (FACT `FUN_14086bfc0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoneLaunch {
    /// f0.
    pub velocity: [f32; 3],
    /// f1: the factor's range.
    pub factor: [f32; 2],
    /// f2: the yaw's range, in degrees.
    pub yaw: [f32; 2],
    /// The place's f15.f1.f2 (FACT `FUN_14086c100`, +0x198).
    pub level: bool,
}

/// The 0x11A place that throws its spawns at its holder's brain target (FACT, the class
/// `throwtarget`, `FUN_14086ad90`; the Titans' spit, snake and salvo spawners).
pub const THROW_TARGET: &str = "ThrowTarget";

/// A `ThrowTarget` place's numbers, f15.f1 (FACT, its visitor `FUN_14086ec00` and its generator
/// `FUN_14086cc20`): from its bone ([`SpawnPrefabs::bone`]) it solves the lob at f0 under f1 to
/// where its finder's target will be and takes one by f6; each entry leaves at that lob times a
/// factor drawn in f2, turned by a yaw drawn in f3.
#[derive(Debug, Clone, PartialEq)]
pub struct ThrowTarget {
    /// f0 (default 1): the speed.
    pub speed: f32,
    /// f1 (default −15): the gravity its solve and its path test take.
    pub gravity: f32,
    /// f2 (default [1, 1]): the factor's range.
    pub factor: [f32; 2],
    /// f3: the yaw's range, in degrees.
    pub yaw: [f32; 2],
    /// f4 (default 1): entries per target.
    pub entries: i64,
    /// f5.f1's class: its target finder.
    pub finder: String,
    /// f6 (default 0): which lob it takes, 1 the soonest, 2 of two or more the latest, 0 the last
    /// clear one from a random start.
    pub arc: i64,
}

impl ThrowTarget {
    fn read(numbers: &Object<'_>) -> Self {
        let finder = numbers.get(5).and_then(Value::as_object);
        let finder = finder.and_then(|finder| Some(text(finder.get(1)?.as_object()?, 0)));
        Self {
            speed: float(numbers, 0).unwrap_or(1.0),
            gravity: float(numbers, 1).unwrap_or(-15.0),
            factor: floats(numbers, 2, [1.0; 2]),
            yaw: floats(numbers, 3, [0.0; 2]),
            entries: whole(numbers, 4).unwrap_or(1),
            finder: finder.unwrap_or_default(),
            arc: whole(numbers, 6).unwrap_or(0),
        }
    }

    /// Whether the engine runs it: at the brain's target (`NpcTarget`, FACT `FUN_1406c7480`), by
    /// the arc rule 1 or 2 (no Titan holds f6 0, FACT).
    #[must_use]
    pub fn runs(&self) -> bool {
        self.finder.eq_ignore_ascii_case("NpcTarget") && matches!(self.arc, 1 | 2)
    }
}

/// The numbers of a 0x11A's `RandomVelocity` place, f15.f1 (FACT: its visitor `FUN_14086e6c0`
/// reads f4's f0 a vec3 and f1 and f2 vec2s; INFERRED their meanings from Mini Bloom's, which fit
/// S1's one seed at a factor of 1.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RandomVelocity {
    /// f3: where the spawn starts from the holder's feet.
    pub offset: [f32; 3],
    /// f4.f0: its velocity, up and ahead, before the turn and the factor.
    pub velocity: [f32; 3],
    /// f4.f1: the range of the factor on that velocity.
    pub factor: [f32; 2],
    /// f4.f2: the range of the yaw it is turned by, in degrees.
    pub yaw: [f32; 2],
}

impl RandomVelocity {
    fn read(numbers: &Object<'_>) -> Self {
        let empty = Object::default();
        let ranges = numbers.get(4).and_then(Value::as_object).unwrap_or(&empty);
        Self {
            offset: floats(numbers, 3, [0.0; 3]),
            velocity: floats(ranges, 0, [0.0; 3]),
            factor: floats(ranges, 1, [1.0; 2]),
            yaw: floats(ranges, 2, [0.0; 2]),
        }
    }
}

/// The 0x11A place at what its finder finds (FACT, the class `target`, `FUN_14086bb60`; the
/// Dreadnought's World Ender reticle and bomb).
pub const TARGET: &str = "Target";

/// A `Target` place's numbers (FACT, its visitor `FUN_14086eb40`, its generator `FUN_14086ca40`):
/// entry i stands at what its finder found i-th about its holder plus its offset, unturned, at
/// rest, heading 0. Its f1 and f2 lie beside its f1 in the place's object (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct TargetPlace {
    /// f0.
    pub finder: Finder,
    /// f1: whether it scatters its entries, its f1.f0 below its f1.f1 (`FUN_14086d420`).
    pub scatters: bool,
    /// f2, in world axes.
    pub offset: [f32; 3],
}

impl TargetPlace {
    fn read(place: &Object<'_>) -> Self {
        let empty = Object::default();
        let numbers = place.get(1).and_then(Value::as_object).unwrap_or(&empty);
        let finder = numbers.get(0).and_then(Value::as_object).unwrap_or(&empty);
        let scatter = second(place, 1).and_then(Value::as_object);
        let range = |k| scatter.and_then(|scatter| float(scatter, k)).unwrap_or(0.0);
        Self {
            finder: Finder::of(finder, numbers),
            scatters: range(0) < range(1),
            offset: floats(place, 2, [0.0; 3]),
        }
    }
}

/// The 0x11A place that scatters its spawns about its holder (FACT, the class `randominradius`,
/// `FUN_140869ef0`; the Daughter's meteors).
pub const RANDOM_IN_RADIUS: &str = "RandomInRadius";

/// A `RandomInRadius` place's scatter, f15.f1.f4 (FACT `FUN_14086d420`, `FUN_140905ef0`,
/// `FUN_140583a70`): each entry stands at its holder plus a level offset uniform by area over the
/// ring from f0 to f1 (none unless f0 is below f1), floored to its cell, with f2 dropped onto the
/// first cell below that collides, at the cell's centre on its floor, heading 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scatter {
    /// f0 and f1.
    pub radius: [f32; 2],
    /// f2.
    pub drops: bool,
}

impl Scatter {
    fn read(numbers: &Object<'_>) -> Self {
        let empty = Object::default();
        let scatter = numbers.get(4).and_then(Value::as_object).unwrap_or(&empty);
        let radius = [0, 1].map(|k| float(scatter, k).unwrap_or(0.0));
        Self {
            radius,
            drops: boolean(scatter, 2, false),
        }
    }
}

/// The 0x11A place that sets its spawns round its holder (FACT, the install: the cyclone's).
pub const RING: &str = "Ring";

/// The numbers of a 0x11A's `Ring` place, f15.f1: a spawn stands [`Ring::radius`] from the holder
/// and [`Ring::offset`] from there, and leaves at [`Ring::velocity`] turned as its way out, the
/// list evenly round a random start (OBSERVED, every group of the new capture: chickens ×3, gaps
/// of 120°; ring bombs ×7, gaps of 51°; 14 single cyclones).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    /// f0.
    pub radius: f32,
    /// f1: aside, up and out.
    pub velocity: [f32; 3],
    /// f2.
    pub offset: [f32; 3],
}

impl Ring {
    fn read(numbers: &Object<'_>) -> Self {
        Self {
            radius: float(numbers, 0).unwrap_or(0.0),
            velocity: floats(numbers, 1, [0.0; 3]),
            offset: floats(numbers, 2, [0.0; 3]),
        }
    }
}

/// The 0x11A place that fans its spawns before its holder (FACT, the class `arc`,
/// `FUN_14086b9f0`; the Dreadnought's fire patches, the gem novas, the shadow hunter's seekers).
pub const ARC: &str = "Arc";

/// The numbers of a 0x11A's `Arc` place, f15.f1 (FACT, its visitor `FUN_14086e780` and its
/// generator `FUN_14086bbc0`): entry i of n stands [`ArcPlace::offset`], unturned, and
/// [`ArcPlace::radius`] at heading X from its holder, X its holder's heading plus
/// [`ArcPlace::start`] plus i × [`ArcPlace::span`] ÷ max(n − 1, 1) degrees, faces X and leaves at
/// [`ArcPlace::launch`] turned by X.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcPlace {
    /// f0 (default 1).
    pub radius: f32,
    /// f1.
    pub launch: [f32; 3],
    /// f2.
    pub offset: [f32; 3],
    /// f3 (default 180), in degrees.
    pub span: f32,
    /// f4, in degrees.
    pub start: f32,
}

impl ArcPlace {
    pub(super) fn read(numbers: &Object<'_>) -> Self {
        Self {
            radius: float(numbers, 0).unwrap_or(1.0),
            launch: floats(numbers, 1, [0.0; 3]),
            offset: floats(numbers, 2, [0.0; 3]),
            span: float(numbers, 3).unwrap_or(180.0),
            start: float(numbers, 4).unwrap_or(0.0),
        }
    }
}

/// One pair of a 0x282 swap (s1.f2): while it holds, `to` takes `from`'s place (FACT, the
/// install: the ice mage's class gem swaps `basic_attack` for `iceshards`, the note's section
/// 2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Swap {
    /// Field 0.
    pub from: String,
    /// Field 1.
    pub to: String,
}

/// The projectile component 0xAE, each field at the schema's default when left out. What it
/// spawns where it hits or lands, its impact, is its entity's 0x146 ([`Prefab::spawner`],
/// FACT `FUN_140784670`).
#[derive(Debug, Clone, PartialEq)]
pub struct Projectile {
    /// Field 2 (default 10): its life in seconds (FACT `FUN_140787340`; a shooter's own life,
    /// 0xBA f1, takes its place for a shot, the note's section 4.1).
    pub life: f32,
    /// Field 3: its hit.
    pub hit: DamageParameters,
    /// Field 4: its impact's visual effect (FACT, the install: `$VFX_ICEMAGE_FREEZEBLAST_DAMAGE`
    /// on `iceshards_bullet`, the note's section 2.1; who plays it is UNKNOWN).
    pub impact_vfx: String,
    /// Field 5: its impact's sound (as [`Projectile::impact_vfx`]:
    /// `$SFX_ICEMAGE_GEM_ABLTY_ICICLE_HIT_SNARE` on `iceshards_bullet`).
    pub impact_sound: String,
    /// Field 6 (default 0x40F): its collision mask, the groups it meets; bit 0 the blocks
    /// (FACT `FUN_1408bd140`, `FUN_14090e690`; the note's section 3.7).
    pub mask: i64,
    /// Field 7: the body groups it passes through (FACT `FUN_1407843d0`), bit 0 the blocks
    /// (`FUN_1407842c0`); a shot's is its shooter's ([`super::Shooter::pierce`]).
    pub pierce: i64,
    /// Field 10 (default 0x40): its collision group, which a body's mask must hold (FACT
    /// `FUN_14090e690`) and a block type's flags (`FUN_140900800`).
    pub group: i64,
    /// Field 14: it faces its flight, else its shooter's yaw (FACT `FUN_14078e3e0`).
    pub faces_flight: bool,
    /// Field 15: its impact takes its own whole rotation at the hit (FACT `FUN_140784670`).
    pub impact_copies_facing: bool,
    /// Field 24, read without f15: its impact's +z turns onto the contact's normal (FACT
    /// `FUN_140784670`, `FUN_1409064d0`).
    pub impact_faces_normal: bool,
    /// Field 16: its impact goes at the body it stops on, else at the contact (FACT
    /// `FUN_1407851a0`).
    pub impact_at_target: bool,
    /// Field 17: its heal of a friend it meets (FACT `FUN_140784200`, `FUN_140784a00`).
    pub heal: HealingParameters,
    /// Field 18: its hit shape, the area hit about a contact with a body; `None` for kind 0 (the
    /// ice mage's icicle).
    pub shape: Option<MeleeShape>,
    /// Field 19 (default −1): an enum (INFERRED: an entity relation the shot ignores; 1 on
    /// `iceshards_bullet`).
    pub field_19: i64,
    /// Field 20: it spawns its impact when it flies its life out (FACT `FUN_140785d00`).
    pub impact_at_end: bool,
    /// Field 21: liquids stop it too, as the sponges' do (INFERRED: liquid types' flags 0x1001
    /// meet no bullet without it, [`super::Sponge`]; FACT on 21 projectiles of 103-457: the
    /// sponges', the fish foods' and nets', three turrets', two battle royale bombs, tests').
    pub meets_liquids: bool,
    /// Field 23 when field 22 is set: the shape its flight sweeps for bodies, else a point (FACT
    /// `FUN_140784f80`, `FUN_1408bde00`; the ninja's exe check X4). `None` without f22.
    pub body: Option<MeleeShape>,
    /// Field 27 (default true): it spawns its impact at the contact with a body it stops on,
    /// when f16 does not put it at the body (FACT `FUN_1407851a0`).
    pub impact_at_contact: bool,
    /// A 0x22A's turn; `None` for a 0xAE.
    pub returner: Option<Returner>,
}

/// What a 0x22A holds beside 0xAE's fields (FACT, ctor `FUN_140631230`, `FUN_140631b40`,
/// `FUN_1406319e0`), its first section's own defaults the ctor's.
#[derive(Debug, Clone, PartialEq)]
pub struct Returner {
    /// s1.f0 (default 10): past this many blocks from its start, in 3D, it turns.
    pub distance: f32,
    /// s1.f1: the hit that takes f3's place at its turn.
    pub back_hit: DamageParameters,
    /// f11: the body groups it turns on, bit 0 the blocks (a shot writes 0x40F).
    pub turns_on: i64,
    /// f12 (default 1): the turns it makes.
    pub turns: i64,
    /// f13 (default 2): how it turns, 0 by reflecting, 1 back along its way, 2 at its owner.
    pub mode: i64,
    /// f26 (default 1): its speed's factor at a turn.
    pub speed_factor: f32,
}

impl Projectile {
    /// A 0x22A's sections.
    fn returning(doc: &binfab::Document<'_>) -> Self {
        let empty = Object::default();
        let (first, second) = (
            doc.sections.first().unwrap_or(&empty),
            doc.sections.get(1).unwrap_or(&empty),
        );
        Self {
            returner: Some(Returner {
                distance: float(second, 0).unwrap_or(10.0),
                back_hit: DamageParameters::read(
                    second.get(1).and_then(Value::as_object).unwrap_or(&empty),
                ),
                turns_on: whole(first, 11).unwrap_or(0),
                turns: whole(first, 12).unwrap_or(1),
                mode: whole(first, 13).unwrap_or(2),
                speed_factor: float(first, 26).unwrap_or(1.0),
            }),
            ..Self::read(first)
        }
    }

    fn read(object: &Object<'_>) -> Self {
        let empty = Object::default();
        Self {
            life: float(object, 2).unwrap_or(10.0),
            hit: DamageParameters::read(object.get(3).and_then(Value::as_object).unwrap_or(&empty)),
            impact_vfx: text(object, 4),
            impact_sound: text(object, 5),
            mask: whole(object, 6).unwrap_or(0x40F),
            pierce: whole(object, 7).unwrap_or(0),
            group: whole(object, 10).unwrap_or(0x40),
            faces_flight: boolean(object, 14, false),
            impact_copies_facing: boolean(object, 15, false),
            impact_faces_normal: boolean(object, 24, false),
            impact_at_target: boolean(object, 16, false),
            heal: object
                .get(17)
                .and_then(Value::as_object)
                .map(HealingParameters::read)
                .unwrap_or_default(),
            shape: object.get(18).and_then(Value::as_object).and_then(shape),
            field_19: whole(object, 19).unwrap_or(-1),
            impact_at_end: boolean(object, 20, false),
            meets_liquids: boolean(object, 21, false),
            body: boolean(object, 22, false)
                .then(|| object.get(23).and_then(Value::as_object).and_then(shape))
                .flatten(),
            impact_at_contact: boolean(object, 27, true),
            returner: None,
        }
    }
}

impl Default for Projectile {
    /// Each field at the schema's default.
    fn default() -> Self {
        Self::read(&Object::default())
    }
}

/// The explosion component 0xB2: one area hit (FACT `FUN_1406d2890`).
#[derive(Debug, Clone, PartialEq)]
pub struct Explosion {
    /// Field 1: its hit.
    pub hit: DamageParameters,
    /// Field 2: its shape about the entity.
    pub shape: Option<MeleeShape>,
    /// Field 3 (default zero): the shape's offset from the entity, turned with it.
    pub offset: [f32; 3],
    /// Field 5 (default 100): the most entities it hits.
    pub max_targets: i64,
    /// Field 4 (default true): its blast removes its entity, else it stays (FACT, PR map section
    /// 3; the Daughter's meteor bursts hold 0).
    pub removes: bool,
}

/// The pulses 0x244 hits with (FACT `FUN_1406110b0`, `FUN_140611420`, `FUN_140610a90`, xreads.md
/// X1): the first tick pulses, then each tick a period on from the last pulse, on every hostile
/// in the shape, no once-only set, each length of the shape grown with its entity's age, and on
/// each block of the shape by f4's f31 (`FUN_140584240`, `FUN_140765c00`).
#[derive(Debug, Clone, PartialEq)]
pub struct Beam {
    /// Field 0 (default 0.1): seconds between pulses.
    pub period: f32,
    /// Field 1 (default 0): seconds its shape grows for; 0 or less, whole at once.
    pub grow: f32,
    /// Field 2 (default true): it stays at its entity's place; false, it moves with the owner.
    pub stays: bool,
    /// Field 3: its shape about the entity.
    pub shape: Option<MeleeShape>,
    /// Field 4: its hit.
    pub hit: DamageParameters,
}

impl Beam {
    fn read(object: &Object<'_>) -> Self {
        let empty = Object::default();
        Self {
            period: float(object, 0).unwrap_or(0.1),
            grow: float(object, 1).unwrap_or(0.0),
            stays: boolean(object, 2, true),
            shape: object.get(3).and_then(Value::as_object).and_then(shape),
            hit: DamageParameters::read(object.get(4).and_then(Value::as_object).unwrap_or(&empty)),
        }
    }

    /// Its shape on an entity `age` seconds old (FACT `FUN_140611420`: each number × age / f1,
    /// from 0.01 to 1).
    #[must_use]
    pub fn shape_at(&self, age: f32) -> Option<MeleeShape> {
        let by = if self.grow > 0.0 {
            (age / self.grow).clamp(0.01, 1.0)
        } else {
            1.0
        };
        self.shape.map(|shape| shape.scaled(by))
    }

    /// Whether the engine runs all of it: not one that moves with its owner.
    #[must_use]
    pub fn runs_all(&self) -> bool {
        self.stays
    }
}

/// The area 0x158 (FACT, exe 103-457): its first pulse f3 seconds after it enters the world
/// (`FUN_1406e5140`), then one each tick a period on from the last (`FUN_1406e4fd0`), on the
/// authority alone; each applies f0 to every hostile its shape meets at its entity's place, with
/// no once-only set (`FUN_1406e4ec0`, `FUN_1406e4e10`).
#[derive(Debug, Clone, PartialEq)]
pub struct AreaEffect {
    /// Field 0: the effect.
    pub effect: String,
    /// Field 1 (default true): applied as a hit's f16, by its entity's caster or the entity
    /// without one (`FUN_1406c21c0`); else by no one, refreshing no held copy (`FUN_1406c2010`).
    pub by_holder: bool,
    /// Field 2 (default 1): seconds between pulses.
    pub period: f32,
    /// Field 3 (default 0): seconds to the first.
    pub delay: f32,
    /// Field 4: its shape about the entity.
    pub shape: Option<MeleeShape>,
}

impl Explosion {
    fn read(object: &Object<'_>) -> Self {
        let empty = Object::default();
        let mut offset = [0.0; 3];
        for (to, item) in offset.iter_mut().zip(object.items(3).unwrap_or_default()) {
            *to = item.as_f32().unwrap_or(0.0);
        }
        Self {
            hit: DamageParameters::read(object.get(1).and_then(Value::as_object).unwrap_or(&empty)),
            shape: object.get(2).and_then(Value::as_object).and_then(shape),
            offset,
            max_targets: whole(object, 5).unwrap_or(100),
            removes: boolean(object, 4, true),
        }
    }
}

/// The effects 0x140 applies when its entity spawns (FACT `FUN_1406be050`). An ability item's own
/// 0x140 lands on the item, not its player (FACT), so it does nothing and the engine runs none; its
/// readiness still passes (Faerie Dance's).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AtSpawn {
    /// Field 0: effects written inline, each a `polymorphicobject`.
    pub inline: Vec<InlineEffect>,
    /// Field 1: effect prefabs.
    pub effects: Vec<String>,
}

impl AtSpawn {
    fn read(object: &Object<'_>, holder: &str) -> Self {
        let inline = object
            .items(0)
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_sections)
            .enumerate()
            .map(|(index, sections)| InlineEffect {
                class: sections
                    .first()
                    .map(|first| text(first, 0))
                    .unwrap_or_default(),
                prefab: inline_prefab(
                    sections,
                    &format!("{}{INLINE_MARK}{index}", prefab_key(holder)),
                ),
                // The held effect's own list, f0 of its second section, reads into the holder
                // (module docs): every string list numbered 0 in the element.
                effects: sections
                    .iter()
                    .flat_map(|section| section.fields.iter())
                    .filter(|field| field.number == 0)
                    .filter_map(|field| field.value.as_items())
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(prefab_key)
                    .collect(),
            })
            .collect();
        Self {
            inline,
            effects: paths(object, 1),
        }
    }
}

/// An effect written inline in 0x140 f0.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InlineEffect {
    /// Its class (`spawneffectseffect` in the ice mage's, a 0x5C written inline).
    pub class: String,
    /// The effect prefabs it names; one with a [`InlineEffect::prefab`] applies them through it.
    pub effects: Vec<String>,
    /// For a class that is an effect component's own fields, the effect it is, a prefab of its
    /// own at `{holder}#{index}` ([`Prefabs::get`]).
    pub prefab: Option<Box<Prefab>>,
}

/// What joins a holder and an inline effect's index in its path.
const INLINE_MARK: char = '#';

/// The inline classes that are an effect component's own fields, by that component: its class and
/// base first, then what is its s1, then its other sections (OBSERVED, the install's bombs: the
/// same fields as a prefab's 0x12C and 0x13C; FACT, a melee boomerang's bytes, a 0x108's; the
/// Hydrakken's pool's 0x236 and 0x226, FACT the schema's `SpawnRandomEffect.EffectEntry`; the
/// Moon Pistol's 0x11A, INFERRED from its fields, [`super::RANKED_INLINE_CLASS`]; the spawn list's
/// 0x5C, FACT its s1 fields 0 to 12 in the 53 the engine loads (57 in the dump), INFERRED the
/// class).
const INLINE_COMPONENTS: [(&str, u64); 8] = [
    ("spawneffectseffect", APPLY_EFFECTS_COMPONENT),
    ("combateventeffectspawner", TRIGGER_COMPONENT),
    ("periodiceffectspawner", PERIODIC_COMPONENT),
    ("aoeeffectspawner", PULSE_COMPONENT),
    ("onetimeeffectspawner", ONE_TIME_COMPONENT),
    ("spawnrandomeffect", RANDOM_EFFECT_COMPONENT),
    (super::RANKED_INLINE_CLASS, SPAWN_PREFABS_COMPONENT),
    (GRAPPLE_ATTACHED_EFFECT, GRAPPLE_ATTACH_COMPONENT),
];

/// The prefab at `path` of the inline effect `sections`, for a class of [`INLINE_COMPONENTS`].
fn inline_prefab(sections: &[Object<'_>], path: &str) -> Option<Box<Prefab>> {
    let first = sections.first()?;
    let class = text(first, 0);
    let (_, component) = INLINE_COMPONENTS.iter().find(|(name, _)| *name == class)?;
    let s1 = first.fields.iter().skip(2).cloned().collect();
    let parts = [first.get(1)?.as_object()?.clone(), Object { fields: s1 }];
    let sections = parts.into_iter().chain(sections[1..].iter().cloned());
    Some(held_effect(*component, sections.collect(), path))
}

/// The effect of `component` written inline as `sections`, its base first, a prefab at `path`.
pub(super) fn held_effect(component: u64, sections: Vec<Object<'_>>, path: &str) -> Box<Prefab> {
    let doc = Document {
        sections,
        failure: None,
    };
    Box::new(Prefab {
        path: path.to_owned(),
        components: vec![component],
        effect: Some(Effect::read(component, &doc)),
        ..Prefab::default()
    })
}

/// The prefab spawner 0x146, each field at the schema's default when left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spawner {
    /// Field 0: the prefab it spawns.
    pub prefab: String,
    /// Field 1: the spawn type (`KSpawnType`; 1, NpcRanked, for the ice mage's icicle, the
    /// note's section 2.1).
    pub spawn_type: i64,
    /// Field 2: the rank (−1 for the icicle).
    pub rank: i64,
    /// Fields 3 and 4: whether its spawn takes the caster as its owner, and its team (FACT values
    /// 1 in the Hydrakken's shots; false when left out, ours).
    pub owned: [bool; 2],
    /// Field 7: the stats the spawned prefab takes from the caster (INFERRED, as 0x11A f17).
    pub stats: Vec<i64>,
    /// Field 8: the spawn's initial turn, Euler degrees about its own x, y and z after its facing
    /// (FACT the field, `FUN_140794190`; INFERRED the units and order; [90, 0, 0] stands the Lunar
    /// Lancer's Blessing spear up, zero elsewhere).
    pub turn: [f32; 3],
    /// Field 9: a list of prefabs (UNKNOWN; empty in the ice mage's).
    pub field_9: Vec<String>,
}

impl Spawner {
    pub(super) fn read(object: &Object<'_>) -> Self {
        Self {
            prefab: object.str(0).map(prefab_key).unwrap_or_default(),
            spawn_type: whole(object, 1).unwrap_or(0),
            rank: whole(object, 2).unwrap_or(0),
            owned: [boolean(object, 3, false), boolean(object, 4, false)],
            stats: wholes(object, 7),
            turn: floats(object, 8, [0.0; 3]),
            field_9: paths(object, 9),
        }
    }
}

/// The entity finder of 0x1B0 (s0 f6, an `EntityFinder`; FACT `FUN_1406c6350`, the note's
/// section 4.3): candidates from its source in its shape about the caster, filtered, sorted and
/// cut to its count.
#[derive(Debug, Clone, PartialEq)]
pub struct Finder {
    /// f0 (default 1): how many it keeps; negative for all, but under a `Random`
    /// sort as many.
    pub count: i64,
    /// f1's class: where candidates come from (`Chunk`, `Physics`).
    pub source: String,
    /// f1's object's f0: the shape about the caster.
    pub shape: Option<MeleeShape>,
    /// f1's object's f1: the caster's bone the shape stands at; `None` at its feet (FACT, the
    /// source base's slots 11 to 13, `FUN_1406c6fb0` to `FUN_1406c70e0`).
    pub bone: Option<String>,
    /// f1's object's f2: the shape's offset, in the bone's frame.
    pub offset: [f32; 3],
    /// A `Chunk` source's f0, beside its base in f1's object (module docs): the world entity types
    /// it takes (FACT `FUN_1406c80e0`; [`CANDIDATE_TYPES`], [`SERVER_ENTITY`], [`CHUNK_ENTITY`]).
    pub types: Vec<i64>,
    /// A `Chunk` source's f1, beside its types: for its type 0 it takes every player of the world,
    /// whatever its shape (FACT `FUN_1406c80e0`, its +0x1E0 list; INFERRED the players).
    pub everywhere: bool,
    /// f2: what candidates must pass.
    pub filter: Filter,
    /// f3's class (`Random`, `None`, `EntityType`, ...).
    pub sort: String,
    /// f3's f1.f0 for an `EntityType` sort: the world entity types in the order it puts them.
    pub sort_types: Vec<i64>,
}

impl Finder {
    pub(super) fn read(section: &Object<'_>) -> Self {
        let empty = Object::default();
        let finder = section.get(6).and_then(Value::as_object).unwrap_or(&empty);
        Self::of(finder, section)
    }

    /// The `EntityFinder` `finder`, its filter and its sort there or (module docs) in `section`.
    pub(super) fn of(finder: &Object<'_>, section: &Object<'_>) -> Self {
        let held = |field| {
            finder
                .get(field)
                .or_else(|| section.get(field))
                .and_then(Value::as_object)
        };
        let source = finder.get(1).and_then(Value::as_object);
        let base = source.and_then(|source| source.get(1)?.as_object());
        Self {
            count: whole(finder, 0).unwrap_or(1),
            source: source.map(|source| text(source, 0)).unwrap_or_default(),
            shape: base
                .and_then(|base| base.get(0)?.as_object())
                .and_then(shape),
            bone: base
                .map(|base| text(base, 1))
                .filter(|bone| !bone.is_empty()),
            offset: base.map_or([0.0; 3], |base| floats(base, 2, [0.0; 3])),
            types: source
                .and_then(|source| second(source, 0)?.as_items())
                .map(|types| types.iter().filter_map(whole_value).collect())
                .unwrap_or_default(),
            everywhere: source.and_then(|source| second(source, 1)?.as_zigzag()) == Some(1),
            filter: held(2).map(Filter::read).unwrap_or_default(),
            sort: held(3).map(|sort| text(sort, 0)).unwrap_or_default(),
            sort_types: held(3)
                .and_then(|sort| sort.get(1)?.as_object()?.items(0))
                .map(|types| types.iter().filter_map(whole_value).collect())
                .unwrap_or_default(),
        }
    }

    /// The class of it the engine does not run whole (ours): a `Chunk`
    /// taking a type but [`CANDIDATE_TYPES`], [`SERVER_ENTITY`] and [`CHUNK_ENTITY`], or a
    /// [`HAS_COMPONENT`] naming one not in [`COMPONENT_NAMES`].
    #[must_use]
    pub fn unrun(&self) -> Option<&'static str> {
        let known = |kind: &i64| {
            CANDIDATE_TYPES.contains(kind) || [SERVER_ENTITY, CHUNK_ENTITY].contains(kind)
        };
        let unnamed = (self.filter.nodes().into_iter()).any(|node| match node {
            Filter::Class { name, tag, .. } => {
                super::finder_class(name) == Some(HAS_COMPONENT) && component_named(tag).is_none()
            }
            Filter::Set { .. } => false,
        });
        let chunk = self.chunk() && !self.types.iter().all(known);
        (chunk.then_some("Chunk")).or(unnamed.then_some(HAS_COMPONENT))
    }

    /// Whether it finds no one for want of a shape: kind 0, but for a `Chunk` whose f1 takes its
    /// type 0 anywhere (FACT `FUN_1406c80e0`; libretrv-world runs that).
    #[must_use]
    pub fn shapeless(&self) -> bool {
        let anywhere = self.chunk() && self.everywhere && self.types.contains(&0);
        self.shape.is_none() && !anywhere
    }

    /// Whether its source is `Chunk`, whatever its case ([`super::finder_class`]).
    fn chunk(&self) -> bool {
        super::finder_class(&self.source) == Some("Chunk")
    }

    /// Whether its filter tests its candidates' owner anywhere in it (a `HasTag` or `HasComponent`
    /// f1 or f2, FACT `FUN_1406c5b10`, `FUN_1406c5a40`), so that it finds minions alone.
    #[must_use]
    pub fn owned(&self) -> bool {
        (self.filter.nodes().iter())
            .any(|node| matches!(node, Filter::Class { owner, .. } if *owner != TagOwner::Any))
    }

    /// Whether it finds a player's allies: its filter holds a `HasTag` of [`ALLY_TAG`] (FACT, the
    /// install: Ally Up's `big_ally_aoe` and the dogs' `dogs_increased_bones_aoe_ally_aoe`, the
    /// only two that name it, both with a searcher test).
    #[must_use]
    pub fn finds_allies(&self) -> bool {
        (self.filter.nodes().iter()).any(|node| {
            matches!(node, Filter::Class { name, tag, .. }
                if super::finder_class(name) == Some(HAS_TAG) && tag.eq_ignore_ascii_case(ALLY_TAG))
        })
    }

    /// Its filter's classes, a set's members at any depth but not the sets.
    pub fn filters(&self) -> impl Iterator<Item = &str> {
        let nodes = self.filter.nodes().into_iter();
        nodes.filter_map(|node| match node {
            Filter::Class { name, .. } if !name.is_empty() => Some(name.as_str()),
            _ => None,
        })
    }
}

/// A finder's filter (f2): a class with its own fields (f1), or a set of filters (FACT, the
/// install; `FUN_1406c4040`). Left out, it is a class of no name, which passes every candidate.
#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    /// A class (`Hostile`, `IsOwner`, ...); for `HasTag` and `preventfiltertag` f0 its tag, for
    /// `HasComponent` f0 its component's name, and for `HasTag` and `HasComponent` f1 and f2 its
    /// owner test.
    Class {
        name: String,
        tag: String,
        owner: TagOwner,
    },
    /// `SetAll` (every member passes, an empty one too; FACT `0x1406c2c40`) or `SetAny` (one
    /// member passes, an empty one none; FACT `0x1406c2b80`), its members in order.
    Set { all: bool, members: Vec<Filter> },
}

impl Default for Filter {
    fn default() -> Self {
        Self::class("")
    }
}

/// A `HasTag`'s test of a candidate's owner (FACT `FUN_1406c5b10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TagOwner {
    /// No test (f1 and f2 false).
    #[default]
    Any,
    /// f1: its owner is the searching entity.
    Searcher,
    /// f2 (f1 false): it and the searching entity have an owner, the same one.
    Shared,
}

impl Filter {
    /// The class `name` with no fields.
    #[must_use]
    pub fn class(name: &str) -> Self {
        Self::Class {
            name: name.to_owned(),
            tag: String::new(),
            owner: TagOwner::Any,
        }
    }

    fn read(object: &Object<'_>) -> Self {
        let empty = Object::default();
        let name = text(object, 0);
        let fields = object.get(1).and_then(Value::as_object).unwrap_or(&empty);
        let is = |class: &str| name.eq_ignore_ascii_case(class);
        if is(SET_ALL) || is(SET_ANY) {
            let members = fields.items(0).unwrap_or_default().iter();
            let members = members.filter_map(|member| member.as_sections()?.first());
            return Self::Set {
                all: is(SET_ALL),
                members: members.map(Self::read).collect(),
            };
        }
        let owner = match (boolean(fields, 1, false), boolean(fields, 2, false)) {
            _ if !is(HAS_TAG) && !is(HAS_COMPONENT) => TagOwner::Any,
            (true, _) => TagOwner::Searcher,
            (false, true) => TagOwner::Shared,
            (false, false) => TagOwner::Any,
        };
        let tagged = is(HAS_TAG) || is(PREVENT_FILTER_TAG) || is(HAS_COMPONENT);
        Self::Class {
            tag: if tagged {
                text(fields, 0)
            } else {
                String::new()
            },
            name,
            owner,
        }
    }

    /// It and its members at any depth, the sets before their members.
    #[must_use]
    pub fn nodes(&self) -> Vec<&Self> {
        let mut nodes = vec![self];
        let mut next = 0;
        while let Some(node) = nodes.get(next).copied() {
            if let Self::Set { members, .. } = node {
                nodes.extend(members);
            }
            next += 1;
        }
        nodes
    }

    /// Its class's name, or its set's (`SetAll`, `SetAny`).
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Class { name, .. } => name,
            Self::Set { all: true, .. } => SET_ALL,
            Self::Set { all: false, .. } => SET_ANY,
        }
    }
}

/// The world entity types a `Chunk` takes of today's candidates (FACT, `KWorldEntityType`, table
/// `0x141354060`): players (0) and creatures (44), trvd's candidates alike (ours).
pub const CANDIDATE_TYPES: [i64; 2] = [0, 44];

/// The world entity type `ServerEntity` (FACT, the same table), a stationary target's: the client
/// has no class of it, so none is ever told.
pub const SERVER_ENTITY: i64 = 40;

/// The world entity type `ChunkEntity` (FACT, the same table): in trvd the bodies and fuses
/// ([`Prefab::is_body`]) alone (ours).
pub const CHUNK_ENTITY: i64 = 39;

/// The filter class of the candidates whose tags hold its tag (FACT `FUN_1406c5b10`).
pub const HAS_TAG: &str = "HasTag";

/// The tag a player's ally or familiar holds (FACT, the client tests entities for it; trvd's
/// spawns of both carry it in their 0xD4).
pub const ALLY_TAG: &str = "playerally";

/// The filter class of the candidates that hold tags but not its tag (FACT `0x1406c2960`).
pub const PREVENT_FILTER_TAG: &str = "preventfiltertag";

/// The filter class of the candidates whose prefab holds the component its f0 names, its f1 and
/// f2 [`HAS_TAG`]'s owner tests (FACT `FUN_1406c5a40`, `FUN_1408c4840`: the name equals f0).
pub const HAS_COMPONENT: &str = "HasComponent";

/// The component names a [`HAS_COMPONENT`] reads, each with its kind (ours: the client registers
/// its components with an empty name, FACT `FUN_1408eb0a0`; INFERRED from the one install user,
/// the Pirate Captain's Doubloon). A name not here leaves its finder unrun
/// ([`Finder::unrun`]).
pub const COMPONENT_NAMES: [(&str, u64); 1] = [("fuelupgrade", FUEL_UPGRADES_COMPONENT)];

/// The kind of the component [`COMPONENT_NAMES`] names `name`.
#[must_use]
pub fn component_named(name: &str) -> Option<u64> {
    (COMPONENT_NAMES.iter()).find_map(|&(named, kind)| (named == name).then_some(kind))
}

/// The filter sets whose members all pass, or one (FACT, the class names at `0x1413583c0`).
pub const SET_ALL: &str = "SetAll";
/// See [`SET_ALL`].
pub const SET_ANY: &str = "SetAny";

/// The second field numbered `number`: a polymorphic object's own field beside its held object's
/// of the same number (module docs).
fn second<'o, 'a>(object: &'o Object<'a>, number: u64) -> Option<&'o Value<'a>> {
    let mut same = object.fields.iter().filter(|field| field.number == number);
    same.nth(1).map(|field| &field.value)
}

/// The blueprint model 0x4A.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    /// Field 0: the blueprint.
    pub blueprint: String,
    /// Field 1 (default 1/12): the mesh's scale.
    pub scale: f32,
}

impl Model {
    fn read(object: &Object<'_>) -> Self {
        Self {
            blueprint: text(object, 0),
            scale: float(object, 1).unwrap_or(1.0 / 12.0),
        }
    }
}

/// A bool field (a zigzag varint, 0 or 1), `default` when absent.
pub(super) fn boolean(object: &Object<'_>, number: u64, default: bool) -> bool {
    whole(object, number).map_or(default, |v| v != 0)
}

/// A double field.
pub(super) fn double(object: &Object<'_>, number: u64) -> Option<f64> {
    object.get(number).and_then(Value::as_f64)
}

/// An integer field in any of the forms the install writes them: a zigzag varint, a signed
/// varint (the `EntityFinder`'s count, FACT the install), four or eight bytes.
pub(super) fn whole(object: &Object<'_>, number: u64) -> Option<i64> {
    object.get(number).and_then(whole_value)
}

fn whole_value(value: &Value<'_>) -> Option<i64> {
    match value {
        Value::Varint(_) | Value::Signed(_) => value.as_zigzag(),
        Value::Fixed32(bits) => Some(i64::from(i32::from_le_bytes(bits.to_le_bytes()))),
        Value::Fixed64(bits) => Some(i64::from_le_bytes(bits.to_le_bytes())),
        _ => None,
    }
}

/// The integers of a list field.
pub(super) fn wholes(object: &Object<'_>, number: u64) -> Vec<i64> {
    object
        .items(number)
        .unwrap_or_default()
        .iter()
        .filter_map(whole_value)
        .collect()
}

/// The prefab paths of a list field ([`prefab_key`]), empty ones left out.
pub(super) fn paths(object: &Object<'_>, number: u64) -> Vec<String> {
    strings(object, number)
        .iter()
        .map(|path| prefab_key(path))
        .filter(|path| !path.is_empty())
        .collect()
}

/// A list field of `N` floats, `default` when it holds another count.
pub(super) fn floats<const N: usize>(
    object: &Object<'_>,
    number: u64,
    default: [f32; N],
) -> [f32; N] {
    let items = object.items(number).unwrap_or_default();
    let floats: Vec<f32> = items.iter().filter_map(Value::as_f32).collect();
    floats.try_into().unwrap_or(default)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::binfab::{Element, Entity, Field, assemble_entity, encode_sections};

    #[test]
    fn a_prefab_boxes_its_rare_large_components() {
        // 4,528 bytes with every component inline, for each of 103-457's 13,874 prefabs; 1,832
        // with the fourteen that few prefabs hold boxed.
        let size = std::mem::size_of::<Prefab>();
        assert!(size <= 1_900, "{size} bytes");
    }
    use crate::varint::zigzag;

    pub(in crate::tables) fn field(number: u64, value: Value<'static>) -> Field<'static> {
        Field { number, value }
    }

    pub(in crate::tables) fn int(number: u64, value: i64) -> Field<'static> {
        field(number, Value::Varint(zigzag(value)))
    }

    pub(in crate::tables) fn real(number: u64, value: f32) -> Field<'static> {
        field(number, Value::Fixed32(value.to_bits()))
    }

    pub(in crate::tables) fn long(number: u64, value: f64) -> Field<'static> {
        field(number, Value::Fixed64(value.to_bits()))
    }

    pub(in crate::tables) fn string(number: u64, value: &'static str) -> Field<'static> {
        field(number, Value::Bytes(value.as_bytes()))
    }

    pub(in crate::tables) fn strings_of(number: u64, items: &[&'static str]) -> Field<'static> {
        field(
            number,
            Value::Vector {
                items: items
                    .iter()
                    .map(|item| Value::Bytes(item.as_bytes()))
                    .collect(),
                element: Element::Scalar(8),
                header_extra: 0,
            },
        )
    }

    pub(in crate::tables) fn ints_of(number: u64, items: &[i64]) -> Field<'static> {
        field(
            number,
            Value::Vector {
                items: items.iter().map(|&n| Value::Varint(zigzag(n))).collect(),
                element: Element::Scalar(0),
                header_extra: 0,
            },
        )
    }

    pub(in crate::tables) fn object(fields: Vec<Field<'static>>) -> Value<'static> {
        Value::Object(Object { fields })
    }

    pub(in crate::tables) fn objects_of(number: u64, items: Vec<Value<'static>>) -> Field<'static> {
        field(
            number,
            Value::Vector {
                items,
                element: Element::Composite(2),
                header_extra: 0,
            },
        )
    }

    /// A component body of these sections.
    pub(in crate::tables) fn body(sections: Vec<Vec<Field<'static>>>) -> Vec<u8> {
        let sections: Vec<Object<'static>> = sections
            .into_iter()
            .map(|fields| Object { fields })
            .collect();
        encode_sections(&sections)
    }

    pub(in crate::tables) fn prefab(components: Vec<(u64, Vec<u8>)>) -> Vec<u8> {
        assemble_entity(&Entity {
            kind: 0x4E,
            id: 0,
            components,
        })
    }

    /// An effect base of `duration` seconds.
    pub(in crate::tables) fn base(duration: f32) -> Vec<Field<'static>> {
        vec![int(3, 1), real(4, duration), real(7, 1.0), real(25, 1.0)]
    }

    /// A made-up `DamageParameters` of `flat` + `factor` × the spell stat, putting `on_hit` on the
    /// target.
    pub(in crate::tables) fn hit(flat: i64, factor: f32, on_hit: &'static str) -> Value<'static> {
        object(vec![
            int(2, 150),
            int(11, 1),
            real(12, factor),
            string(16, on_hit),
            field(32, Value::Fixed64(u64::from_le_bytes(flat.to_le_bytes()))),
        ])
    }

    /// A fixed array of the floats `items`.
    fn reals(items: &[f32]) -> Value<'static> {
        Value::FixedArray {
            items: items.iter().map(|v| Value::Fixed32(v.to_bits())).collect(),
            element: Element::Scalar(4),
        }
    }

    /// A made-up `KShape` sphere.
    pub(in crate::tables) fn sphere(radius: f32) -> Value<'static> {
        object(vec![int(0, 1), real(1, radius)])
    }

    fn read(components: Vec<(u64, Vec<u8>)>) -> Prefab {
        Prefab::read("Prefabs/Abilities/Zq/Thing.binfab", &prefab(components)).unwrap()
    }

    #[test]
    fn prefab_keys_fold_case_and_drop_the_prefix_and_the_extension() {
        assert_eq!(
            prefab_key("Prefabs/Abilities/Zq/Snare.binfab"),
            "abilities/zq/snare"
        );
        assert_eq!(
            prefab_key("equipment/zq_weapon.prefab"),
            "equipment/zq_weapon"
        );
        assert_eq!(prefab_key(" abilities/zq/x "), "abilities/zq/x");
        assert_eq!(prefab_key(""), "");
        // A path its own key is read as it is; any other one is keyed first.
        for path in ["abilities/zq/x", "", "a b/c", "abilities/zq/x#0"] {
            assert!(is_key(path) && prefab_key(path) == path, "{path}");
        }
        for path in [
            "Abilities/x",
            " a",
            "a ",
            "prefabs/a",
            "a.binfab",
            "a.prefab",
            "x .binfab",
        ] {
            assert!(!is_key(path), "{path}");
        }
    }

    #[test]
    fn a_cooldown_change_with_no_slots_covers_all_but_its_exceptions() {
        let change = CooldownChange {
            add: -7.0,
            multiply: 1.0,
            slots: Vec::new(),
            may_lengthen: false,
            except: vec![7],
        };
        assert!(change.covers(3) && !change.covers(7));
    }

    #[test]
    fn a_stat_effect_reads_its_base_its_modifiers_and_its_tags() {
        let modifier = object(vec![
            int(0, 8),
            int(1, 4),
            real(2, 0.25),
            string(3, "zqslow"),
        ]);
        let mut first = base(2.5);
        first.extend([int(10, 1), strings_of(11, &["zqimmune"])]);
        let snare = read(vec![
            (0x2E, body(vec![vec![real(3, -10.0)]])),
            (
                STAT_EFFECT_COMPONENT,
                body(vec![
                    first,
                    vec![
                        field(4, object(vec![objects_of(0, vec![modifier])])),
                        int(9, 1),
                    ],
                ]),
            ),
            (0x104, body(vec![vec![]])),
            (
                TAGS_COMPONENT,
                body(vec![vec![
                    strings_of(0, &["zq_snare"]),
                    strings_of(1, &["zq_added"]),
                ]]),
            ),
        ]);
        assert_eq!(snare.path, "abilities/zq/thing");
        assert_eq!(
            snare.components,
            [0x2E, STAT_EFFECT_COMPONENT, 0x104, TAGS_COMPONENT]
        );
        assert_eq!(snare.tags, ["zq_snare", "zq_added"]);
        assert_eq!(snare.gravity, Some(-10.0));
        let effect = snare.effect.as_ref().unwrap();
        assert_eq!(effect.component, STAT_EFFECT_COMPONENT);
        assert_eq!(
            effect.base,
            EffectBase {
                world_check: true,
                duration: 2.5,
                player_factor: 1.0,
                unique: true,
                immunity: vec!["zqimmune".into()],
                removable: false,
                factor: 1.0,
            }
        );
        let EffectDetail::Stats(stats) = &effect.detail else {
            panic!("{:?}", effect.detail)
        };
        assert!(stats.holder_is_source);
        assert_eq!(
            stats
                .modifiers
                .iter()
                .map(|m| (m.stat, m.op, m.amount, m.label.as_str()))
                .collect::<Vec<_>>(),
            [(8, 4, 0.25, "zqslow")]
        );
        assert!(snare.reaches().is_empty());
    }

    #[test]
    fn an_effect_left_empty_takes_the_schemas_defaults() {
        let bare = read(vec![(BARE_EFFECT_COMPONENT, body(vec![vec![]]))]);
        let effect = bare.effect.unwrap();
        assert_eq!(effect.detail, EffectDetail::Bare);
        assert!(effect.base.world_check);
        assert!(effect.base.duration < 0.0, "never ends");
        assert_eq!((effect.base.player_factor, effect.base.factor), (1.0, 1.0));
        assert!(!effect.base.unique && effect.base.immunity.is_empty());
        assert_eq!(bare.gravity, None, "no transform");
    }

    #[test]
    fn a_shield_effect_reads_its_modifiers_and_its_shield() {
        let modifier = object(vec![int(0, 11), int(1, 1), real(2, -0.25)]);
        let ward = read(vec![(
            SHIELD_EFFECT_COMPONENT,
            body(vec![
                base(4.0),
                vec![field(4, object(vec![objects_of(0, vec![modifier])]))],
                vec![
                    int(1, 3),
                    real(3, 0.1),
                    string(6, "zq"),
                    int(8, 0),
                    real(12, 1.0),
                    real(13, 2.0),
                    int(14, 2),
                    int(15, 9),
                ],
            ]),
        )]);
        let EffectDetail::Shield { stats, shield } = ward.effect.unwrap().detail else {
            panic!("not a shield")
        };
        assert_eq!(stats.modifiers.len(), 1);
        assert!(!stats.holder_is_source);
        assert_eq!(
            shield,
            Shield {
                uses: 3,
                threshold: 0.1,
                field_6: "zq".into(),
                field_7: -1.0,
                consumed: false,
                field_11: false,
                clamp_min: 1.0,
                clamp_max: 2.0,
                min_distance: 2,
                max_distance: 9,
            }
        );
        // Left out: no limit of uses, a threshold of −1, under which the shield clamps no hit
        // (`FUN_14078bbb0`), and it goes after its uses.
        let open = read(vec![(
            SHIELD_EFFECT_COMPONENT,
            body(vec![base(4.0), vec![], vec![]]),
        )]);
        let EffectDetail::Shield { shield, .. } = open.effect.unwrap().detail else {
            panic!("not a shield")
        };
        assert_eq!(
            (shield.uses, shield.threshold, shield.consumed),
            (-1, -1.0, true)
        );
    }

    #[test]
    fn a_stun_reads_whether_it_freezes_the_animation() {
        let stun = read(vec![(
            STUN_COMPONENT,
            body(vec![base(1.5), vec![int(2, 0), int(3, 1)]]),
        )]);
        assert_eq!(
            stun.effect.unwrap().detail,
            EffectDetail::Stun(Stun {
                freezes_animation: false,
                field_3: true,
            })
        );
        let plain = read(vec![(STUN_COMPONENT, body(vec![base(1.5)]))]);
        assert_eq!(
            plain.effect.unwrap().detail,
            EffectDetail::Stun(Stun {
                freezes_animation: true,
                field_3: false,
            })
        );
    }

    #[test]
    fn a_damage_over_time_reads_its_three_hits_and_its_interval() {
        let burn = read(vec![(
            DAMAGE_OVER_TIME_COMPONENT,
            body(vec![
                base(3.0),
                vec![
                    field(1, hit(10, 1.5, "abilities/zq/Daze")),
                    field(2, hit(0, 0.0, "")),
                    field(3, hit(0, 0.25, "")),
                    long(5, 0.75),
                ],
            ]),
        )]);
        let EffectDetail::Damage(damage) = &burn.effect.as_ref().unwrap().detail else {
            panic!("not a damage over time")
        };
        assert_eq!((damage.start.hit.flat, damage.start.hit.factor), (10, 1.5));
        assert_eq!(damage.start.on_hit, "abilities/zq/daze");
        assert_eq!(damage.tick.hit.factor, 0.25);
        assert_eq!(damage.end.hit.factor, 0.0);
        assert_eq!(damage.interval, 0.75);
        // Its hits are also among the prefab's, where they sit.
        assert_eq!(
            burn.hits
                .iter()
                .map(|(kind, field, _)| (*kind, *field))
                .collect::<Vec<_>>(),
            [(0x138, 1), (0x138, 2), (0x138, 3)]
        );
        assert_eq!(
            burn.reaches(),
            ["abilities/zq/daze", "abilities/zq/daze"],
            "through its hit and through its start"
        );
    }

    #[test]
    fn a_trigger_and_a_pulse_read_their_second_sections_and_name_what_they_apply() {
        let trigger = read(vec![(
            TRIGGER_COMPONENT,
            body(vec![
                base(-1.0),
                vec![string(0, "abilities/zq/Seed"), int(6, 0)],
                vec![
                    int(1, 1),
                    long(5, 0.25),
                    int(6, 0),
                    int(13, 1),
                    string(16, "zqshot"),
                    int(23, 2),
                    int(28, 1),
                    strings_of(30, &["zqblocked"]),
                ],
            ]),
        )]);
        let EffectDetail::Trigger(on_hit) = &trigger.effect.as_ref().unwrap().detail else {
            panic!("not a trigger")
        };
        let flags = (on_hit.on_dealt, on_hit.on_holder, on_hit.applies.by_holder);
        assert_eq!(flags, (true, false, false));
        assert_eq!((on_hit.dealt_tag.as_str(), on_hit.chance), ("zqshot", 0.25));
        assert!(on_hit.on_low_victim && on_hit.blocked_tags == ["zqblocked"]);
        // Left out: no heal, no begin, no cooldown; its crit event and its every-Nth run.
        let rest = (on_hit.on_healed, on_hit.on_begin, on_hit.cooldown);
        assert_eq!(rest, (false, -1, 0.0));
        assert!(on_hit.on_critical && on_hit.every == 2);
        assert!(on_hit.unread.is_empty());
        assert_eq!(trigger.reaches(), ["abilities/zq/seed"]);
        // f21 removes as f20, and f33 and f34 are energy shares.
        let shares = vec![int(14, 1), int(21, 1), real(33, 0.0), real(34, 0.5)];
        let wings = read(vec![(
            TRIGGER_COMPONENT,
            body(vec![
                base(-1.0),
                vec![string(0, "abilities/zq/wings")],
                shares,
            ]),
        )]);
        let EffectDetail::Trigger(wings) = &wings.effect.as_ref().unwrap().detail else {
            panic!("not a trigger")
        };
        let shares = (wings.energy_at_most, wings.energy_at_least);
        assert_eq!(shares, (Some(0.0), Some(0.5)));
        assert!(wings.removes_at_end && wings.unread.is_empty());
        // f22 gates every hit and death event, f1's and f17's too, and
        // is unread beside a heal's (f15); f16 beside f3 alone is unread.
        let gated = |s2: Vec<_>| {
            let s1 = vec![string(0, "abilities/zq/meat")];
            let trigger = read(vec![(TRIGGER_COMPONENT, body(vec![base(-1.0), s1, s2]))]);
            match trigger.effect.map(|effect| effect.detail) {
                Some(EffectDetail::Trigger(trigger)) => trigger,
                _ => panic!("not a trigger"),
            }
        };
        let tag = || string(22, "zqnet");
        for event in [9, 1, 17] {
            let gated = gated(vec![int(event, 1), tag()]);
            assert!(
                gated.dead_tag == "zqnet" && gated.unread.is_empty(),
                "{event}"
            );
        }
        assert!(gated(vec![int(17, 1)]).on_kill);
        assert_eq!(gated(vec![int(15, 1), tag()]).unread, [22]);
        assert_eq!(gated(vec![int(3, 1), string(16, "zq")]).unread, [16]);
        assert!(
            gated(vec![int(0, 1), int(3, 1), string(16, "zq")])
                .unread
                .is_empty()
        );
        // f26 hears f27's damage type, none at its default −1, and f35
        // a low holder.
        let typed = |s2: Vec<_>| {
            let s1 = vec![string(0, "abilities/zq/burn")];
            let trigger = read(vec![(TRIGGER_COMPONENT, body(vec![base(-1.0), s1, s2]))]);
            match trigger.effect.map(|effect| effect.detail) {
                Some(EffectDetail::Trigger(trigger)) => trigger,
                _ => panic!("not a trigger"),
            }
        };
        let spell = typed(vec![int(26, 1), int(27, 1)]);
        assert!(spell.on_dealt_type == Some(1) && spell.unread.is_empty());
        assert_eq!(typed(vec![int(26, 1)]).on_dealt_type, None);
        let low = typed(vec![int(35, 1), long(7, 0.15), int(25, 1)]);
        assert!(low.on_low && low.fell_unheard_effects && low.unread.is_empty());
        assert!(low.on_dealt_type.is_none() && !low.on_taken);
        let pulse = read(vec![(
            PULSE_COMPONENT,
            body(vec![
                base(10.0),
                vec![string(0, "abilities/zq/Burn")],
                vec![long(1, 0.8)],
            ]),
        )]);
        let EffectDetail::Pulse(aura) = &pulse.effect.as_ref().unwrap().detail else {
            panic!("not a pulse")
        };
        let timing = (aura.period, aura.delay, aura.at_holder);
        assert_eq!((timing, aura.applies.by_holder), ((0.8, 0.0, false), true));
        assert_eq!(pulse.reaches(), ["abilities/zq/burn"]);
    }

    #[test]
    fn a_drop_reads_its_table_and_a_pickup_item_names_what_it_applies() {
        let drop = read(vec![
            (DROP_COMPONENT, body(vec![base(-1.0)])),
            (
                DROP_TABLE_COMPONENT,
                body(vec![vec![
                    int(0, 5),
                    string(5, "abilities/zq/Item"),
                    string(18, "$ZQ"),
                    real(19, 45.0),
                ]]),
            ),
        ]);
        let Some(EffectDetail::Drop(found)) = drop.effect.as_ref().map(|effect| &effect.detail)
        else {
            panic!("not a drop")
        };
        assert_eq!((found.count, found.reach), (5, 45.0));
        assert_eq!((found.sound.as_str(), found.unread), ("$ZQ", false));
        assert_eq!(drop.reaches(), ["abilities/zq/item"]);
        let item = read(vec![(
            PICKUP_COMPONENT,
            body(vec![vec![strings_of(0, &["abilities/zq/Cure"])]]),
        )]);
        assert_eq!(item.reaches(), ["abilities/zq/cure"]);
    }

    #[test]
    fn a_pick_reads_its_entries_and_a_basic_place_where_its_spawns_stand() {
        let entries = vec![object(vec![string(0, "abilities/zq/One"), real(1, 1.5)])];
        let pick = read(vec![(
            RANDOM_EFFECT_COMPONENT,
            body(vec![base(-1.0), vec![objects_of(0, entries), int(2, 0)]]),
        )]);
        let EffectDetail::Random(random) = &pick.effect.as_ref().unwrap().detail else {
            panic!("not a pick")
        };
        assert_eq!(random.entries, [("abilities/zq/one".to_owned(), 1.5)]);
        assert!(random.as_hit && !random.runs_all());
        assert_eq!(pick.reaches(), ["abilities/zq/one"]);
        let numbers = object(vec![
            field(0, reals(&[0.0, 1.0, 0.0])),
            field(1, reals(&[0.0, 8.0, 0.0])),
        ]);
        let place = object(vec![string(0, "basic"), field(1, numbers)]);
        let spawn = read(vec![(
            SPAWN_PREFABS_COMPONENT,
            body(vec![base(-1.0), vec![field(15, place)]]),
        )]);
        let EffectDetail::Spawn(spawn) = &spawn.effect.as_ref().unwrap().detail else {
            panic!("not a spawn")
        };
        let launch = BoneLaunch {
            velocity: [0.0, 1.0, 0.0],
            factor: [1.0; 2],
            yaw: [0.0; 2],
            level: false,
        };
        assert_eq!(
            (spawn.offset, spawn.launch),
            ([0.0, 8.0, 0.0], Some(launch))
        );
    }

    #[test]
    fn an_applier_an_intercept_a_spawner_and_a_heal_name_what_they_reach() {
        let applier = read(vec![(
            APPLY_EFFECTS_COMPONENT,
            body(vec![
                base(-1.0),
                vec![strings_of(0, &["abilities/zq/a", "abilities/zq/b"])],
            ]),
        )]);
        assert_eq!(applier.reaches(), ["abilities/zq/a", "abilities/zq/b"]);
        let entry = object(vec![
            string(0, "abilities/zq/Next"),
            strings_of(1, &["abilities/zq/a"]),
        ]);
        let counter = read(vec![(
            INTERCEPT_COMPONENT,
            body(vec![
                base(4.0),
                vec![
                    int(2, 1),
                    int(3, 1),
                    objects_of(8, vec![entry]),
                    int(9, 0),
                    int(10, 1),
                ],
            ]),
        )]);
        let EffectDetail::Intercept(intercept) = &counter.effect.as_ref().unwrap().detail else {
            panic!("not an intercept")
        };
        assert_eq!(
            (
                intercept.mode,
                intercept.removes,
                intercept.own_caster,
                intercept.cast,
                intercept.sourced
            ),
            (1, true, false, false, true)
        );
        assert_eq!(
            intercept.entries,
            [InterceptEntry {
                into: "abilities/zq/next".into(),
                intercepts: vec!["abilities/zq/a".into()],
            }]
        );
        assert_eq!(counter.reaches(), ["abilities/zq/next", "abilities/zq/a"]);
        let spawner = read(vec![(
            SPAWN_PREFABS_COMPONENT,
            body(vec![
                base(-1.0),
                vec![
                    int(1, 2),
                    int(13, 1),
                    field(15, object(vec![string(0, "Zqplace")])),
                    strings_of(16, &["abilities/zq/boom"]),
                    ints_of(17, &[3, 9]),
                ],
            ]),
        )]);
        let EffectDetail::Spawn(spawn) = &spawner.effect.as_ref().unwrap().detail else {
            panic!("not a spawner")
        };
        assert_eq!(spawn.spawn_type, 2);
        assert_eq!(spawn.place, "Zqplace");
        assert_eq!(spawn.prefabs, ["abilities/zq/boom"]);
        assert_eq!(spawn.stats, [3, 9]);
        assert_eq!(spawn.flags, [true, true, true, true, false, false]);
        assert_eq!(spawner.reaches(), ["abilities/zq/boom"]);
        let heal = object(vec![
            real(1, 0.25),
            int(2, 3),
            string(6, "abilities/zq/Glow"),
            field(7, Value::Fixed64(9)),
        ]);
        let healer = read(vec![(
            HEAL_COMPONENT,
            body(vec![base(-1.0), vec![field(9, heal)]]),
        )]);
        let EffectDetail::Heal { heal, .. } = &healer.effect.as_ref().unwrap().detail else {
            panic!("not a heal")
        };
        assert_eq!(
            (
                heal.health_share,
                heal.health,
                heal.energy_share,
                heal.energy
            ),
            (0.25, 9, 0.0, 3)
        );
        assert_eq!(healer.reaches(), ["abilities/zq/glow"]);
    }

    #[test]
    fn a_swap_names_its_pairs_and_a_slot_swap_its_slot_types() {
        let pair = object(vec![
            string(0, "abilities/zq/Shoot"),
            string(1, "abilities/zq/Shoot2"),
        ]);
        let swap = read(vec![(
            SWAP_COMPONENT,
            body(vec![base(-1.0), vec![objects_of(2, vec![pair])]]),
        )]);
        assert!(
            swap.reaches().is_empty(),
            "what a swap puts on the bar is an ability of its own"
        );
        assert_eq!(
            swap.effect.unwrap().detail,
            EffectDetail::Swap(vec![Swap {
                from: "abilities/zq/shoot".into(),
                to: "abilities/zq/shoot2".into(),
            }])
        );
        let slots = read(vec![(
            SLOT_SWAP_COMPONENT,
            body(vec![base(-1.0), vec![int(8, 30), int(9, 17)]]),
        )]);
        assert_eq!(
            slots.effect.unwrap().detail,
            EffectDetail::SlotSwap(SlotSwap {
                plays: 30,
                picker: 17,
                ends_at_begin: false,
                ends_mid_use: true,
            })
        );
    }

    #[test]
    fn an_unknown_effect_kind_keeps_its_number_and_its_base() {
        let odd = read(vec![(0x7FA, body(vec![base(9.0), vec![int(0, 1)]]))]);
        let effect = odd.effect.unwrap();
        assert_eq!(
            (effect.component, effect.detail),
            (0x7FA, EffectDetail::Other)
        );
        assert_eq!(effect.base.duration, 9.0);
        // A component that is no effect makes no effect.
        assert!(read(vec![(0x2E, body(vec![vec![]]))]).effect.is_none());
    }

    #[test]
    fn an_ability_entity_reads_its_projectile_gravity_explosion_removal_and_spawns() {
        let shot = read(vec![
            (0x2E, body(vec![vec![real(3, -12.0)]])),
            (
                PROJECTILE,
                body(vec![vec![
                    real(2, 4.0),
                    field(3, hit(30, 2.0, "abilities/zq/chill")),
                    string(4, "$ZQ_SPLASH"),
                    string(5, "$ZQ_THUD"),
                    int(6, 1),
                    field(
                        17,
                        object(vec![real(1, 0.5), string(5, "abilities/zq/Mark")]),
                    ),
                    field(18, sphere(0.25)),
                    int(19, 1),
                ]]),
            ),
            (
                SPAWNER_COMPONENT,
                body(vec![vec![
                    string(0, "abilities/zq/Impact"),
                    int(1, 1),
                    int(2, -1),
                    ints_of(7, &[1, 7]),
                    field(8, reals(&[90.0, 0.0, 0.0])),
                ]]),
            ),
            (
                MODEL_COMPONENT,
                body(vec![vec![string(0, "zq_chunk"), real(1, 0.5)]]),
            ),
        ]);
        let projectile = shot.projectile.as_deref().unwrap();
        assert_eq!(
            (projectile.life, projectile.mask, projectile.field_19),
            (4.0, 1, 1)
        );
        assert_eq!(projectile.shape, Some(MeleeShape::Sphere { radius: 0.25 }));
        assert_eq!(projectile.hit.hit.flat, 30);
        assert_eq!(
            (
                projectile.impact_vfx.as_str(),
                projectile.impact_sound.as_str()
            ),
            ("$ZQ_SPLASH", "$ZQ_THUD")
        );
        assert_eq!(shot.gravity, Some(-12.0));
        assert_eq!(
            shot.spawner.as_deref(),
            Some(&Spawner {
                prefab: "abilities/zq/impact".into(),
                spawn_type: 1,
                rank: -1,
                owned: [false; 2],
                stats: vec![1, 7],
                turn: [90.0, 0.0, 0.0],
                field_9: Vec::new(),
            })
        );
        assert_eq!(
            shot.model,
            Some(Model {
                blueprint: "zq_chunk".into(),
                scale: 0.5,
            })
        );
        assert_eq!(projectile.heal.health_share, 0.5);
        assert_eq!(
            shot.reaches(),
            [
                "abilities/zq/chill",
                "abilities/zq/impact",
                "abilities/zq/mark"
            ]
        );
        // A projectile left empty: ten seconds, mask 0x40F, a sphere of 1 (the KShape's own
        // defaults), no relation, no hit.
        let empty = read(vec![(PROJECTILE, body(vec![vec![]]))]);
        let projectile = empty.projectile.unwrap();
        assert_eq!(
            (projectile.life, projectile.mask, projectile.field_19),
            (10.0, 0x40F, -1)
        );
        assert_eq!(projectile.hit.hit, crate::tables::DamageInfo::DEFAULT);
        assert!(!projectile.heal.heals());
        let boom = read(vec![
            (
                EXPLOSION,
                body(vec![vec![
                    field(1, hit(5, 1.0, "")),
                    field(2, sphere(2.0)),
                    field(3, reals(&[0.0, -1.5, 0.25])),
                    int(5, 7),
                ]]),
            ),
            (TIMED_REMOVAL_COMPONENT, body(vec![vec![long(0, 0.5)]])),
        ]);
        let explosion = boom.explosion.unwrap();
        assert_eq!(
            (
                explosion.hit.hit.flat,
                explosion.shape,
                explosion.offset,
                explosion.max_targets
            ),
            (
                5,
                Some(MeleeShape::Sphere { radius: 2.0 }),
                [0.0, -1.5, 0.25],
                7
            )
        );
        assert_eq!(boom.lifetime, Some(0.5));
        let forever = read(vec![
            (EXPLOSION, body(vec![vec![]])),
            (TIMED_REMOVAL_COMPONENT, body(vec![vec![]])),
        ]);
        assert_eq!(forever.explosion.unwrap().max_targets, 100);
        assert_eq!(forever.lifetime, Some(-1.0));
    }

    #[test]
    fn effects_at_spawn_read_their_list_and_their_inline_effects() {
        // An inline effect as the tree reads it: its class and base, then its own list and
        // flags, which land in the holder's first section (module docs), and an empty last one.
        let inline = Value::Sections(vec![
            Object {
                fields: vec![
                    string(0, "spawneffectseffect"),
                    field(1, object(base(1.0))),
                    strings_of(0, &["abilities/zq/Puddle"]),
                    int(1, 1),
                    int(2, 0),
                    int(4, 1),
                ],
            },
            Object::default(),
        ]);
        let impact = read(vec![(
            AT_SPAWN_COMPONENT,
            body(vec![vec![
                objects_of(0, vec![inline]),
                strings_of(1, &["abilities/zq/blast_spawner"]),
            ]]),
        )]);
        let at_spawn = impact.at_spawn.as_ref().unwrap();
        let [inline] = &at_spawn.inline[..] else {
            panic!("{at_spawn:?}");
        };
        assert_eq!(inline.class, "spawneffectseffect");
        assert_eq!(inline.effects, ["abilities/zq/puddle"]);
        // A 0x5C of its own, held and on its holder's owner.
        let held = inline.prefab.as_ref().and_then(|held| held.effect.as_ref());
        let Some(EffectDetail::Apply(list)) = held.map(|held| &held.detail) else {
            panic!("{inline:?}");
        };
        let flags = (list.held, list.ends_children, list.to_owner);
        assert_eq!(
            (&list.effects[..], flags),
            (&inline.effects[..], (true, false, true))
        );
        assert_eq!(at_spawn.effects, ["abilities/zq/blast_spawner"]);
        assert_eq!(
            impact.reaches(),
            ["abilities/zq/puddle", "abilities/zq/blast_spawner"]
        );
    }

    /// An `EntityFinder`'s count and its `Chunk` source of a sphere of `radius`.
    fn finder_source(count: i64, radius: f32) -> Vec<Field<'static>> {
        vec![
            field(0, Value::Signed(count)),
            field(
                1,
                object(vec![
                    string(0, "Chunk"),
                    field(1, object(vec![field(0, sphere(radius))])),
                    // The source class's second section, read into the holder.
                    ints_of(0, &[0, 3]),
                    int(1, 0),
                ]),
            ),
        ]
    }

    fn class_object(class: &'static str, held: Vec<Field<'static>>) -> Value<'static> {
        object(vec![string(0, class), field(1, object(held))])
    }

    #[test]
    fn a_finder_reads_its_shape_filter_and_sort_wherever_the_reader_puts_them() {
        // As the tree reads the install's finders: the filter and the sort beside the finder.
        let set = class_object(
            "SetAll",
            vec![objects_of(
                0,
                vec![
                    class_object("Hostile", vec![]),
                    class_object("Zqable", vec![]),
                ],
            )],
        );
        let shifted = read(vec![(
            FINDER_COMPONENT,
            body(vec![
                vec![
                    field(6, object(finder_source(3, 4.5))),
                    field(2, set),
                    field(3, class_object("Random", vec![])),
                ],
                vec![],
            ]),
        )]);
        let finder = *shifted.finder.unwrap();
        assert_eq!(
            finder,
            Finder {
                count: 3,
                source: "Chunk".into(),
                shape: Some(MeleeShape::Sphere { radius: 4.5 }),
                bone: None,
                offset: [0.0; 3],
                types: vec![0, 3],
                everywhere: false,
                filter: Filter::Set {
                    all: true,
                    members: vec![Filter::class("Hostile"), Filter::class("Zqable")],
                },
                sort: "Random".into(),
                sort_types: Vec::new(),
            }
        );
        assert_eq!(finder.filters().collect::<Vec<_>>(), ["Hostile", "Zqable"]);
        // Kind 0 finds no one, but a `Chunk` whose f1 takes its type 0 anywhere.
        let blind = Finder {
            shape: None,
            ..finder.clone()
        };
        assert!(!finder.shapeless() && blind.shapeless());
        let anywhere = Finder {
            everywhere: true,
            ..blind
        };
        assert!(!anywhere.shapeless());
        assert!(
            Finder {
                types: vec![3],
                ..anywhere
            }
            .shapeless()
        );
        // Inside the finder, as a reader of the whole class would put them; a negative count.
        let mut whole = finder_source(-2, 7.0);
        whole.push(field(2, class_object("Friendly", vec![])));
        whole.push(field(3, class_object("None", vec![])));
        let nested = read(vec![(
            FINDER_COMPONENT,
            body(vec![vec![field(6, object(whole))]]),
        )]);
        let finder = nested.finder.unwrap();
        assert_eq!(
            (finder.count, finder.filter.name(), finder.sort.as_str()),
            (-2, "Friendly", "None")
        );
        assert_eq!(finder.filters().collect::<Vec<_>>(), ["Friendly"]);
        // Left out: one candidate, no shape, no classes.
        let empty = read(vec![(FINDER_COMPONENT, body(vec![vec![]]))]);
        let finder = empty.finder.unwrap();
        assert_eq!((finder.count, finder.shape), (1, None));
        assert_eq!(finder.filters().count(), 0);
    }

    #[test]
    fn the_table_reads_what_its_starts_reach_breadth_first_and_notes_the_missing() {
        let applier = prefab(vec![(
            APPLY_EFFECTS_COMPONENT,
            body(vec![
                base(-1.0),
                vec![strings_of(0, &["abilities/zq/Snare", "abilities/zq/gone"])],
            ]),
        )]);
        let snare = prefab(vec![(STAT_EFFECT_COMPONENT, body(vec![base(2.0)]))]);
        let files = BTreeMap::from([
            ("abilities/zq/applier".to_owned(), applier),
            ("abilities/zq/snare".to_owned(), snare),
            ("abilities/zq/broken".to_owned(), b"not a prefab".to_vec()),
        ]);
        let mut reads = Vec::new();
        let table = Prefabs::load(
            [
                "abilities/zq/applier".to_owned(),
                "abilities/zq/broken".to_owned(),
            ],
            |path| {
                reads.push(path.to_owned());
                Ok(Fetched::of(path, files.get(path).map(Vec::as_slice)))
            },
        )
        .expect("no read fails");
        assert_eq!(
            reads,
            [
                "abilities/zq/applier",
                "abilities/zq/broken",
                "abilities/zq/snare",
                "abilities/zq/gone"
            ]
        );
        assert_eq!(table.len(), 2);
        assert!(table.get("Abilities/Zq/Snare").is_some());
        assert!(table.is_missing("abilities/zq/gone"));
        assert_eq!(table.missing().collect::<Vec<_>>(), ["abilities/zq/gone"]);
        // A file that does not parse is noted apart, and a reach that meets it says so.
        assert!(table.get("abilities/zq/broken").is_none());
        assert_eq!(
            table.unreadable().collect::<Vec<_>>(),
            ["abilities/zq/broken"]
        );
        let broken = table.reach(["abilities/zq/broken"]);
        assert!(broken.prefabs.is_empty() && broken.absent.is_empty());
        assert_eq!(broken.unreadable, ["abilities/zq/broken"]);
        let reach = table.reach(["abilities/zq/applier"]);
        assert_eq!(
            reach
                .prefabs
                .iter()
                .map(|prefab| prefab.path.as_str())
                .collect::<Vec<_>>(),
            ["abilities/zq/applier", "abilities/zq/snare"]
        );
        assert_eq!(reach.absent, ["abilities/zq/gone"]);
        // A loop ends.
        let looping = prefab(vec![(
            APPLY_EFFECTS_COMPONENT,
            body(vec![base(-1.0), vec![strings_of(0, &["abilities/zq/a"])]]),
        )]);
        let looped = Prefabs::load(["abilities/zq/a".to_owned()], |path| {
            Ok(Fetched::of(path, Some(&looping)))
        })
        .expect("no read fails");
        // A read that fails is an error, not a missing prefab.
        let failed = Prefabs::load(["abilities/zq/a".to_owned()], |path| {
            Err(crate::Error::NotFound(path.to_owned()))
        });
        assert!(failed.is_err());
        assert_eq!(looped.len(), 1);
        assert_eq!(looped.reach(["abilities/zq/a"]).prefabs.len(), 1);
    }

    /// The reviver's channel is its 0x182's 4 s (FACT, the install).
    #[test]
    fn the_revivers_channel_reads_from_its_0x182() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = crate::Install::open(root).unwrap();
        let data = install.read("prefabs/ability_reviver.binfab").unwrap();
        let reviver = Prefab::read("ability_reviver", &data).unwrap();
        assert_eq!(reviver.revive_channel, Some(4.0));
    }

    /// The 103-475 install's slow falls, each of which gained a field in 0x1F8's own section
    /// (classes-475-deltas): every one still reads as its effect, and Solarion's wings end in a
    /// 4 s fall refused in PvP worlds (475 sets its f3 false) beside a new 1.5 s twin that is not
    /// (FACT, the 475 files).
    #[test]
    fn the_475_slow_falls_read_and_the_solar_wings_end_has_a_pvp_twin() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = crate::Install::open(root).unwrap();
        let read = |path: &str| {
            let data = install.read(&format!("prefabs/{path}.binfab")).ok()?;
            let effect = Prefab::read(path, &data)?.effect?;
            (effect.component == SLOW_FALL_COMPONENT).then_some(effect.base)
        };
        let falls = [
            "abilities/gunslinger/revamp/blast_jump_effect_slowfall",
            "abilities/lunarlancer/revamp/lunar_leap_effect_slowfall",
            "abilities/mods_01/neonninja/float_like_slowfall",
            "abilities/trickster/jump_slowfall",
            "abilities/dragon/gemopal_slowfall",
            "abilities/equipment/mount_ball_fatfishy_slowfall",
            "abilities/solarion/solar_wings_effect",
        ];
        for fall in falls {
            assert!(read(fall).is_some(), "{fall}");
        }
        let Some(pvp) = read("abilities/solarion/solar_wings_end_effect_pvp") else {
            return; // a 103-457 install, which has no twin
        };
        let pve = read("abilities/solarion/solar_wings_end_effect").unwrap();
        assert_eq!((pve.duration, pve.world_check), (4.0, false));
        assert_eq!((pvp.duration, pvp.world_check), (1.5, true));
    }

    /// The G.A.S. battery's chain as the host's G2b test mirrors it (FACT, the 475 files): its
    /// 0x12A list, the lower 0x37E with one list a tier, the upper cumulative, and the tier-3
    /// upgrade's block list.
    #[test]
    fn the_battery_chain_reads_its_managers_and_an_upgrades_blocks() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = crate::Install::open(root).unwrap();
        let battery = |name: &str| format!("abilities/discovery/battery/{name}");
        let read = |path: &str| {
            let data = install.read(&format!("prefabs/{path}.binfab")).unwrap();
            Prefab::read(path, &data).unwrap()
        };
        let detail = |path: &str| read(path).effect.unwrap().detail;
        let worn = read("abilities/discovery/battery").item_effects.unwrap();
        assert_eq!(worn.effects, [battery("battery_debuff_delay")]);
        let manager = |name: &str| match detail(&battery(name)) {
            EffectDetail::TierManager(manager) => manager,
            other => panic!("{name}: {other:?}"),
        };
        let (lower, upper) = (
            manager("battery_lower_debuff_manager"),
            manager("battery_upper_debuff_manager"),
        );
        assert_eq!((lower.cumulative, upper.cumulative), (false, true));
        assert_eq!((lower.tiers.len(), upper.tiers.len()), (6, 6));
        assert_eq!(
            lower.tiers[1],
            [1, 2].map(|n| battery(&format!("cave_damage_tier1_25_percent_{n}")))
        );
        assert_eq!(upper.tiers[1], [battery("cave_damage_50_percent")]);
        assert_eq!(upper.tiers[4], [battery("cave_damage_tier4")]);
        let EffectDetail::Intercept(upgrade) = detail(&battery("intercept_debuff_tier3")) else {
            panic!("not an intercept");
        };
        let blocked = [
            "cave_damage_tier2",
            "cave_damage_tier1_25_percent_1",
            "cave_damage_tier3",
        ];
        assert_eq!(upgrade.mode, 1);
        assert_eq!(upgrade.entries.len(), 1);
        assert_eq!(upgrade.entries[0].intercepts, blocked.map(battery));
        let EffectDetail::Drain(tier4) = detail(&battery("cave_damage_tier4")) else {
            panic!("not a drain");
        };
        assert_eq!((tier4.period, tier4.health), (1.0, 14));
    }

    /// The Geode hazards as the host's G6 tests mirror them (FACT, the 475 files): the flower's
    /// aggro, its explode ability's finder gate, the fuse, the explosion, a turret's shot, its
    /// cloud and the cloud's damage; the cave pathpainter's converter caps one cell.
    #[test]
    fn the_geode_hazards_read_as_the_g6_tests_mirror_them() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = crate::Install::open(root).unwrap();
        let read = |path: &str| {
            let data = install.read(&format!("prefabs/{path}.binfab")).unwrap();
            Prefab::read(path, &data).unwrap()
        };
        let dot = |path: &str| match read(path)
            .effect
            .map(|effect| (effect.base.duration, effect.detail))
        {
            Some((duration, EffectDetail::Damage(dot))) => (duration, dot),
            other => panic!("{path}: {other:?}"),
        };
        let flower = read("npc/discovery/blastflower_purplecave");
        assert_eq!((flower.search, flower.team), (Some(14.0), Some(2)));
        let explode = read("abilities/npc/discovery/blastflower_explode");
        let gate = explode.gate_finder.unwrap();
        assert_eq!(gate.shape, Some(MeleeShape::Sphere { radius: 4.0 }));
        let (life, fuse) = dot("abilities/npc/discovery/blastflower_kill_self");
        assert_eq!(
            (life, fuse.interval, fuse.tick.hit.health_share),
            (10.0, 0.5, 0.166_666_7)
        );
        let blast = read("abilities/npc/discovery/blastflower_effect_green_explosion");
        let blast = blast.explosion.unwrap();
        assert_eq!(blast.shape, Some(MeleeShape::Sphere { radius: 4.0 }));
        assert_eq!(blast.offset, [0.0, 1.3, 0.0]);
        let hit = blast.hit.hit;
        assert_eq!(
            (hit.power, hit.health_share, hit.block_damage),
            (Some(500), 0.25, 130)
        );
        let cloud = "abilities/environment/geode_trap_aimed_cloud_area_green";
        let shot = read("abilities/environment/geode_trap_aimed_bomb_projectile_green");
        let flight = shot.projectile.unwrap();
        assert_eq!((flight.mask, flight.group), (1039, 64));
        assert_eq!(shot.spawner.unwrap().prefab, cloud);
        let area = read(cloud);
        assert_eq!(area.lifetime, Some(6.0));
        let inline = area.at_spawn.unwrap().inline.remove(0).prefab.unwrap();
        let Some(EffectDetail::Pulse(pulse)) = inline.effect.map(|effect| effect.detail) else {
            panic!("no pulse");
        };
        assert_eq!(pulse.shape, Some(MeleeShape::Sphere { radius: 3.0 }));
        assert_eq!(
            pulse.applies.effect,
            "abilities/environment/geode_trap_aimed_cloud_damage"
        );
        let (_, damage) = dot("abilities/environment/geode_trap_aimed_cloud_damage");
        assert_eq!((damage.start.hit.flat, damage.start.hit.energy), (2, 6));
        let paint = read("abilities/discovery/pathpainter/paint_blocks_effect_0")
            .effect
            .unwrap();
        let EffectDetail::Convert(paint) = paint.detail else {
            panic!("not a converter");
        };
        assert_eq!(paint.cap, Some(1));
    }
}
