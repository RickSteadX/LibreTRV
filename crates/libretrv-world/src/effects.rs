//! An instance's effects: what the class abilities put on players, mobs and ability entities,
//! held, checked, refreshed, intercepted and ended. Only the authority adds or ends an effect
//! (FACT), so [`EffectStore`] is trvd's copy of what it holds, one per instance; each effect
//! takes its id from the registry's counter ([`crate::EntityIds`]).
//!
//! A holder is one of `entities.rs`'s holder store: a player, a mob, or an ability entity with a
//! 0x140, whose effects take no f7 and start no cooldown, whose mods go nowhere, and whose adds
//! name the entity as where they came from (OBSERVED).
//!
//! `apply` takes one prefab to one holder: the holder's intercepts (0x1B4) may catch it, CanApply
//! may refuse it, a copy may refresh a held one, else it is added; [`Application`] says what became
//! of each prefab, and `MAX_DEPTH` and `MAX_STEPS` stop content that loops. The kinds with state
//! have their own files. The sources of the rules:
//! - CanApply refuses a held unique, an immunity tag, a running cooldown, failed requirements
//!   (0x1DE), PvP-only kinds outside PvP and a second slot swap (FACT `FUN_1407a0da0`,
//!   `FUN_1407a1000`).
//! - A 0x5C applies its list at each apply, a refresh's too (OBSERVED), with s1.f4 to its
//!   holder's owner (FACT `FUN_140792a30`); held when s1.f2 is false, it ends with a child its
//!   s1.f7 lists (FACT), with s1.f6 at the tick after its holder begins an
//!   item without `NO_INTERACTION_DESPAWN` (FACT `FUN_140793400`); its delay s1.f10 fires at the
//!   first tick at or past it (FACT `FUN_140792c10`; the end OBSERVED 103-463 capture:
//!   the World Ender's bomb came 1.01 s after its delay's add, its base f4 1 and its s1.f10 1.5, 3
//!   of 3).
//! - Not held: a 0x226, one entry by weight (FACT `FUN_140797330`), but a mob's with a told shape
//!   held and told for a tick (OBSERVED, `TOLD_TICK`), and a 0x2A6, the effect of one
//!   listener by weight (FACT `FUN_140797620`; `listener`); a 0x236, its s1.f0 once (FACT
//!   `FUN_140703910`); a 0x220, its holder's removal set anew (FACT `FUN_1406ed7f0`).
//! - A copy from the same caster refreshes as its base's [`libretrv_content::tables::Refreshes`] lets;
//!   a 0x108's fire copy takes no refresh alone (FACT `FUN_1406bbd20`; the fire's INFERRED); a
//!   player's chain's from any caster (FACT `FUN_1406c0560`); a leech and an intercept as
//!   `FUN_1406ed2b0` and `FUN_1406e6600` say (FACT). An added one goes in map f0 for a hit's f16,
//!   in f1 with `TRANSIENT` for an applier's (INFERRED); a worn item's refreshes none (FACT), nor a
//!   0x158's by no one (FACT, `Sim::apply_area`).
//! - A holder's tags are its prefab's plus its effects' (INFERRED: a stun's `no attack` reads as
//!   its holder's); a requirement's `Tags` counts a player's bar items too (ours: the exe's test
//!   reads no bar, but `boomeranger_ability` sits on a bar item alone and its cuts ran in 18 of 18
//!   triples, OBSERVED).
//! - A 0x1B4 with s1.f3 goes after each fire, with f6 catches its caster's effects alone (FACT);
//!   mode 2 fires when a listed effect leaves its holder (FACT
//!   `FUN_1406e6d30`, `FUN_1406e6670`), not at a bulk end (ours).
//! - A mob's cooldown of a path starts when an apply of base f9 lands (FACT the check, then the
//!   refresh's start, `FUN_1406c0560`; INFERRED the writer and the others).
//! - An effect lasts f4 × f25 seconds, × f7 on a player, a negative one forever, and ends at the
//!   first tick past its end or at its prefab's 0x142 (FACT `FUN_1406ed5f0`); a heal (0x1D6) heals
//!   once at the first tick after its add (FACT `FUN_1406e5e90`), and with s1.f8 then forgets its
//!   player's last death save (FACT `FUN_1408c1be0`); a slot use (0x234) uses its holder's bar item
//!   of its slot type as its 0x10E runs (FACT `FUN_1407b5340`, [`crate::flask`]).
//! - A damage over time puts its s1.f8 mods on its holder and each refresh grows its hits by s1.f11
//!   (FACT `FUN_14066a110`, `FUN_140669c90`); a shield's count of uses starts again at a refresh
//!   (FACT `FUN_14078bb80`).
//! - Played animation 0x2BA as a heal (FACT `FUN_1405fba90`); fuel change 0x20C (FACT
//!   `FUN_1406de0e0`, [`crate::fuel`]); absorb 0x260, its holder gone 0.001 s on with f5 (FACT
//!   `FUN_1405f2f70`, `FUN_1406c22a0`); renew
//!   0x1C8 (FACT `FUN_140734f40`; the check `FUN_1406bd950` is unread).
//! - A removal (0x2F6) ends the first held effect of each of its paths and each carrying its tags,
//!   neither held nor told (FACT `FUN_14069b650`; INFERRED the order).
//! - Tier managers (0x37E) follow their holder's 0x37C tier (FACT exe.md §3.2, `tiers`).
//! - Fuel tiers (0x1CE) follow their holder's pool (FACT `FUN_1406df160`, `FUN_1406dea80`,
//!   `FUN_1406ded30`); a cooldown change (0x22C) is never refreshed (FACT `FUN_1406f7ca0`,
//!   [`crate::cooldowns`]); a slot swap (0x12E) ends its holder's others, and with f2 its item's
//!   begin gives the picker back (FACT `FUN_1407a1880`, `FUN_1407a1490`).
//! - Every player is told of an add, a changing refresh and a removal, but not of the server-only
//!   kinds (`SERVER_ONLY`) nor an intercept (OBSERVED: none in three goldens); a grapple's attach
//!   0x27E is told (OBSERVED); a held 0x5C's stats child on a player is not (INFERRED: OBSERVED 11
//!   of 11 ghost forms), nor a fuel tier's (OBSERVED the Vanguardian's one wear); a `Via::System`
//!   one tells its mods alone, its refresh its `ResetActivationTime` alone (OBSERVED 0 of 317 in a
//!   0x102); a mob's self-cast its 0x142 ends is told (OBSERVED 103-463 capture: the
//!   Hydrakken's two magnet auras in f1 from its splitter's tick to their 3 s).
//! - A class switch ends those of the old bar's items and those whose 0x210 names another class
//!   (FACT the fields; INFERRED that a held effect's owner is its holder).
//!
//! An effect that asks something of its holder's objectives ([`Prefab::objective`]: 0x392's
//! trigger, 0x854's removal, 0x856's track) tells the world host so once it lands on a player
//! ([`WorldEvent::ObjectiveChanged`]); a 0x854 or 0x856 has no effect base and is nothing more.
//!
//! Research, "the note" below: docs/research/abilities-icemage.md, section 3.6. No effect's values,
//! nor any player's health, energy or stats, go to a log.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    APPLY_EFFECTS_COMPONENT, AbilityUse, Applies, ApplyEffects, Aura, BARE_EFFECT_COMPONENT,
    Condition, CooldownChange, DRAIN_COMPONENT, DamageInfo, EffectBase, EffectDetail,
    FUEL_POOLS_COMPONENT, GRAPH_MODE, GRAPPLE_ATTACH_COMPONENT, INTERCEPT_COMPONENT,
    InterceptEntry, Modifier, Periodic, Prefab, Prefabs, RandomEffect, Readiness, Requirements,
    SLOT_SWAP_COMPONENT, STAT_EFFECT_COMPONENT, SlotCooldown, StatEffect, TAGS_COMPONENT, UseKind,
    prefab_key,
};
use tracing::{debug, trace};

use crate::abilities::NO_REDUCTION;
use crate::ability_entities::{life_end, root_of, spawn_effects};
use crate::cooldowns::{Cooldowns, SILENT, START_SOUND, Started};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Instance, Landed, Sim, Vitals};
use crate::mobs::sheet::{FIRST_EFFECT_KEY, MobModifier, SheetChange};
use crate::motion::Blocks;
use crate::stats::{MAX_HEALTH, POWER_RANK, Source, StatSheet};

/// The intercept's modes that catch an effect (FACT `FUN_1406e6a70`).
pub(crate) const INTERCEPTING_MODES: [i64; 3] = [0, 1, 5];

/// The intercept's mode that blocks the effect it catches (FACT `FUN_1406e6a70`).
pub(crate) const BLOCKING_MODE: i64 = 1;

/// The intercept's mode that catches an effect at its removal (FACT `FUN_1406e6d30`).
const REMOVAL_MODE: i64 = 2;

/// The tag of an effect no intercept catches (FACT `FUN_1406e6a70`; compared without case, ours).
pub(crate) const NOT_INTERCEPTABLE: &str = "NotInterceptable";

/// The tag an applier adds to the effects it builds, 0xD4 f1 (FACT `FUN_1406c2460`; OBSERVED on
/// the iceshards stun and snare and on `freezeblast_effect_damage`, section 3.6).
pub(crate) const TRANSIENT: &str = "transient";

/// The tag of an item whose begin leaves its holder's 0x5C with s1.f6 held (FACT `FUN_140793400`;
/// compared without case, ours).
pub(crate) const NO_INTERACTION_DESPAWN: &str = "nointeractiondespawn";

/// The kinds the players are never told of: the intercept, the apply-effects and the
/// spawn-prefabs effects (OBSERVED: none of their paths in hub-world, against 20 iceshards stuns
/// and 23 snares, section 3.6; INFERRED: instant and bookkeeping effects never reach the wire),
/// the keys a player wears (OBSERVED: none on any Boomeranger's wire),
/// and the trigger, the periodic self-apply and the scale a chloromancer's plant holds from its
/// birth (OBSERVED: its birth carries no 0x102), and the scale 0x156 it derives from (ours: a told
/// one's end would shrink the shape a client has, unasked, FACT `FUN_140737490`), and the bare
/// effect (OBSERVED: the Solarion's `familiar_rebirth_delay` never, in five goldens), but
/// one that holds a [`VFX_MODULE`], and the jump trigger (OBSERVED: the Fae Trickster's never, 0 of
/// 4 switch frames), and the aura, as a held 0x5C (ours: no golden holds one),
/// and the ride trigger (OBSERVED: the Vanguardian's `divebomb_effect_mount` never),
/// and the cooldown watcher (FACT: its start runs on the authority alone;
/// OBSERVED: none of the Revenant's passive told, 1 of 1), and the flask's
/// spawners, the slot use 0x234, the consume listener 0x1E0 and the player-event one 0x2A2
/// (OBSERVED hub-world: `flask_auto_use_effect` and `flask_auto_use` 0 times in 7 automatic drinks,
/// `use_flask_criticalhit` only in its cooldown lifecycles, never a 0x102 add; ours for 0x2A2: a
/// client that built a 0x1E0 would hear its own predicted consume and fire it a second time), and
/// the damage reflect 0x2A0 (ours: its listener runs wherever it is held, FACT `FUN_1406ed420`, and
/// trvd alone deals hits; no golden holds one). A held 0x5C or aura with an icon is told all the
/// same ([`libretrv_content::tables::ApplyEffects::icon`]).
pub(crate) const SERVER_ONLY: [u64; 17] = [
    0x1B4, 0x5C, 0x11A, 0x12C, 0x13C, 0x278, 0x2BC, 0x156, 0x1D2, 0x388, 0x240, 0x5A, 0x2B0, 0x234,
    0x1E0, 0x2A2, 0x2A0,
];

/// The VFX module, which names a `.pkfx` particle: a bare effect (0x1D2) holding one is told
/// (INFERRED: the Solarion's untold ones hold none; 10 of the install's,
/// Discovery's jump thruster, omnitool beams and vision swaps, do).
pub(crate) const VFX_MODULE: u64 = 0x21E;

/// A prefab of a [`SERVER_ONLY`] kind that also holds one of these is told all the same: a particle
/// effect, attachment effects, a sound or tags (INFERRED: OBSERVED, 5 goldens of 103-455 to
/// 103-457, each of 63 told ones holds one, each of the Boomeranger's 4 untold none;
/// `minibloom_spawner` told once in the capture of 103-459).
pub(crate) const TOLD_SHAPE: [u64; 4] = [0x2C, 0x16A, 0x12, 0xD4];

/// Whether `found` holds a kind of [`TOLD_SHAPE`], tags only when one is not [`TRANSIENT`]
/// (INFERRED: OBSERVED, the Tomb Raiser's 15 splitters and branches held only it, none told).
pub(crate) fn shows(found: &Prefab) -> bool {
    let only_transient = found
        .tags
        .iter()
        .all(|tag| tag.eq_ignore_ascii_case(TRANSIENT));
    let real = |kind: u64| kind != TAGS_COMPONENT || found.tags.is_empty() || !only_transient;
    TOLD_SHAPE.iter().any(|&kind| found.has(kind) && real(kind))
}

/// Attachment effects, or a sound emitter, one of which a mob's spawner (0x11A) must hold to be
/// told (module docs): OBSERVED 103-463 capture, the Hydrakken's spews 32 of 32 told and the
/// Dreadnought's salvo pods 24 of 24, the spawners without one 0 of 9; FACT that among the
/// Hydrakken's 0x11As only the spews hold one. OBSERVED gap-1-9 §5: the boss mods' spawners with
/// a sound emitter (spiders, mushrooms, saw blade) told for two frames, those without (meteor, ice
/// comet) never.
const TOLD_SPAWNER: [u64; 2] = [0x16A, 0x12];

/// How long such a spawner, or a mob's one-shot 0x5C with a told shape, is held: two ticks, as it
/// goes at the first tick past one and a half (OBSERVED 103-463 capture: the spews went
/// 0.079 to 0.083 s after their adds, 32 of 32, the Hydrakken's rampage splitter 0.076 s on and
/// the Dreadnought's blast splitter 0.080 s on, both in f0; the margin ours).
const TOLD_HOLD: Duration = Duration::from_millis(60);

/// How long a mob's 0x226 with a told shape is held: one tick, as it goes at the first tick past
/// half of one (OBSERVED delves conn 10: `viking_dino_delve_chancetoapply`, whose 0x2C shows it,
/// added in each monolith pack mob's activation and removed in the next frame, 39-41 ms on).
const TOLD_TICK: Duration = Duration::from_millis(20);

/// How near its end a holder is already due, which a 0x220 leaves as it is (FACT `FUN_1406ed7f0`,
/// 1.19 × 10⁻⁷ s).
const ALREADY_DUE: Duration = Duration::from_nanos(119);

/// How long after its start an absorb with f5 removes its holder (FACT `FUN_1405f2f70`).
pub(crate) const ABSORB_REMOVAL: Duration = Duration::from_millis(1);

/// How long past its life a mob's fire holds the damage copy it leaves (module docs): about 0.1 s,
/// so that the copy goes at the first tick at or past its life and 0.1 s (OBSERVED 103-463 capture:
/// the autocannon's 0.05 s copies held 0.162 s, the Sawblade's 0.1 s ones 0.20 s and
/// added again at its next fire, 0.243 s apart, and the Dreadnought's 0.1 s fire copies on itself
/// 0.2 s, about 50). 10 ms under, as the tick ends an effect only past its end (ours).
const COPY_HOLD: Duration = Duration::from_millis(90);

/// The team, 0x0C f1, of a player's entity, its bullets and its effects (OBSERVED: every official
/// player entity, 112 of 112 `iceshards_bullet` spawns, every add of the ice mage's effects with a
/// 0x0C, section 3.6), and of anything cast that is not a mob (ours). At the default 0 the own
/// client's predicted bullets hit their own shooter (FACT `FUN_1408d9500`).
pub const PLAYER_TEAM: i64 = 1;

/// The team of a mob, its bullets and its effects (OBSERVED: 2 in all 31 mob bullets of S1 and in
/// a mob affix's `damage_shield`, section 4.4; FACT, the install: in 39 of the roster's 41
/// prefabs).
pub const MOB_TEAM: i64 = 2;

/// The caster of an effect cast by no one, a worn item's with 0x12A f1 false (FACT
/// `FUN_1406cf620`): its team is 0 ([`crate::entities::Entities::team`]), and the counter never
/// gives this id ([`crate::provisional::FIRST_ENTITY_ID`]).
pub(crate) const NO_CASTER: EntityId = EntityId(0);

/// How deep one apply goes through intercepts and 0x5C lists before it stops (ours: an apply of
/// the ice mage's goes one deep at most, to an intercept's prefab or a 0x5C's list).
pub(crate) const MAX_DEPTH: u8 = 8;

/// How many prefabs one apply reaches before it stops (ours: a 0x5C that lists itself, or an
/// intercept that applies what it catches, would otherwise multiply at every depth; an apply of
/// the ice mage's reaches 5 at most).
pub(crate) const MAX_STEPS: usize = 64;

/// One of the holder's effect maps, 0x102 f0 and f1 (the note's section 3.6; f2's use is
/// UNKNOWN and nothing here puts an effect there).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectMap {
    /// Field 0: what a hit's f16 applied (INFERRED; OBSERVED `icicledrop_effect_snare` and
    /// `freezeblast_effect_stun`).
    F0,
    /// Field 1: what an applier, 0x5C or 0x10E, built (INFERRED; OBSERVED the iceshards stun and
    /// snare, `freezeblast_effect_damage`, `iceward_effect_shield`).
    F1,
}

/// How an effect comes to its holder (`apply`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Via {
    /// A hit's `DamageParameters` f16 (FACT `FUN_1406c21c0`): map f0 (INFERRED, 6 of 6 golden
    /// cases, the note's section 3.6), no `TRANSIENT` tag.
    Hit,
    /// An applier, 0x5C or 0x10E, which builds the effect through `FUN_1406c2460` (FACT) and so
    /// adds `TRANSIENT` (FACT): map f1 (INFERRED, the same 6 cases).
    Applier,
    /// The server's own apply to a player, a jump's or a placed block's (tuning.yaml's `player`,
    /// `Sim::apply_system`; FACT `FUN_1406c2720`): map f1 as an applier's (ours, never told).
    System,
}

impl Via {
    /// The map the effect lands in.
    #[must_use]
    pub fn map(self) -> EffectMap {
        match self {
            Self::Hit => EffectMap::F0,
            Self::Applier | Self::System => EffectMap::F1,
        }
    }

    /// How what a 0x12C or a 0x108 `applies` comes: built `transient`, as an applier's, with its
    /// s1.f9, else as a hit's (FACT).
    fn of(applies: &Applies) -> Self {
        if applies.transient {
            Self::Applier
        } else {
            Self::Hit
        }
    }
}

/// The state a kind's own rules keep on a held effect, set at its add (the module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KindState {
    /// A damage over time's (0x138) next tick, on the instance's clock: the wire's s1.f7 (OBSERVED
    /// the start + 0.5, the note's section 4.3), on the grid of its s1.f5 from its start; `None`
    /// for any other kind, and once its caster is missing.
    pub next_tick: Option<Instant>,
    /// Whether a stun (0x1E4) holds its holder: every stun, from its add to its end.
    pub stunned: bool,
    /// Whether a taunt (0x296) of its caster holds its holder (`taunt`): from its add to its end.
    pub taunts: bool,
    /// The minds a taunt with a finder of its own found last, which take its holder as their
    /// target (`taunt`); `None` for any other kind.
    pub turned: Option<Vec<EntityId>>,
    /// A shield's (0x106 s2) hits counted so far, while it is registered with its holder: from
    /// its add to its end; `None` for any other kind.
    pub shield_hits: Option<u32>,
    /// A damage modifier's (0x20A) with a capacity: the damage of the hits it took so far, from
    /// its add or its last refresh (`shield`); `None` for any other kind.
    pub absorbed: Option<f64>,
    /// A periodic self-apply's (0x13C) or spawner's (0x108) next fire, on the instance's clock
    /// (`periodic`); `None` for any other kind.
    pub next_fire: Option<Instant>,
    /// A scale by health's (0x2BC) factor, or a body scale's (0x156 with s1 f6 false)
    /// (`scale`); `None` for any other kind.
    pub scale: Option<f32>,
    /// A head scale's (0x156 with s1 f6 true) factor (`scale`); `None` for any other kind.
    pub head_scale: Option<f32>,
    /// Whether a damage over time runs its s1.f8 mods and its s1.f11 growth (module docs).
    pub own_rules: bool,
    /// A damage over time's start, end and tick hits (s1.f1 to f3) as its refreshes grew them
    /// under its own rules; `None` until a refresh grew them.
    pub grown: Option<Box<[DamageInfo; 3]>>,
    /// Whether a slot swap (0x12E) gave its picker back at a begin, so that it swaps no more and
    /// ends at the next tick (`kinds`).
    pub given_back: bool,
    /// Whether a held 0x5C with s1.f6 saw its holder begin an item without
    /// `nointeractiondespawn`, so that it ends at the next tick (`kinds`).
    pub despawning: bool,
    /// Whether a leech (0x232) of one use healed, so that it heals no more until a refresh
    /// (`leech`).
    pub leeched: bool,
    /// The tiers fuel tiers (0x1CE) put on, by index, each with the effects it added or refreshed
    /// (`kinds`).
    pub tiers: BTreeMap<usize, Vec<EntityId>>,
    /// A trigger's (0x12C) events heard since its last fire, toward its f23 (`trigger`).
    pub heard: u32,
    /// Whether a trigger's first activation was told (a delve's marker, [`WorldEvent::EffectMarked`]).
    pub marked: bool,
    /// A block trigger's (0x310) last block ids, under the feet and at the body (`trigger`);
    /// `None` until its add's.
    pub blocks: Option<[u16; 2]>,
}

/// One held effect (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    /// Its id, the registry's counter's.
    pub id: EntityId,
    /// Its prefab ([`prefab_key`]).
    pub prefab: String,
    /// The wire id of its effect component (0x110, 0x1E4, ...).
    pub component: u64,
    /// The entity that holds it.
    pub holder: EntityId,
    /// The entity that cast it, 0x0C f0.
    pub caster: EntityId,
    /// What its section 0 f1 carries, as the caller gave it: the ability item, a hit's server-side
    /// source (a bullet's id + 1, OBSERVED 41 of 41), −1, or nothing (the note's sections 3.6 and
    /// 4.3).
    pub source: Option<i64>,
    /// The map it is in.
    pub map: EffectMap,
    /// Whether an applier added `TRANSIENT` to its 0xD4.
    pub transient: bool,
    /// Its tags: its prefab's 0xD4, with `TRANSIENT` when an applier added it.
    pub tags: Vec<String>,
    /// The held 0x5C that applied it, whose end may remove it, the 0x108 whose fire did, or the
    /// 0x12C with f20 whose fire did (`trigger`).
    pub parent: Option<EntityId>,
    /// Whether the players are told of it (module docs).
    pub told: bool,
    /// Whether a refresh tells its player holder its `ResetActivationTime` alone: one the server
    /// put on a player ([`Via::System`], module docs).
    pub rpc_refresh: bool,
    /// When it started, or was last refreshed, on the instance's clock.
    pub start: Instant,
    /// When it ends; `None` for one that never does.
    pub end: Option<Instant>,
    /// When its 0x142 removes it (module docs).
    pub removal: Option<Instant>,
    /// How many times it was refreshed ([`libretrv_content::tables::Refreshes`]).
    pub refreshes: u32,
    /// Its kind's state.
    pub state: KindState,
}

/// Why an effect was not applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The content holds no effect of that path.
    Unknown,
    /// No live player, live mob or effect holder of the instance has that entity id (module docs).
    NoHolder,
    /// It is unique (f10) and the holder holds it.
    Unique,
    /// The holder carries this one of its immunity tags (f11).
    Immune(String),
    /// The holder's cooldown for its path runs.
    Cooldown,
    /// Its requirements (0x1DE) fail on the holder.
    Requirements,
    /// It is a PvP-only damage over time ([`libretrv_content::tables::DamageOverTime::pvp_only`]),
    /// death-save block ([`EffectDetail::SaveBlock`]) or spawn (0x11A f20, FACT `FUN_1407951b0`),
    /// and the world is not PvP.
    PvpOnly,
    /// Its base's f3 is false, and the world is PvP (FACT `FUN_1406bbe00` under `FUN_14092d550`).
    PveOnly,
    /// The apply went deeper than `MAX_DEPTH`, or had reached `MAX_STEPS` prefabs.
    TooDeep,
    /// A copy from the same caster is held and stays as it is: a 0x108's fire by its own shape.
    Held,
    /// It is a slot swap of base f6 false, and its holder holds a slot swap (module docs).
    SwapHeld,
}

/// What became of one prefab an apply reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It is held under this id.
    Added(EntityId),
    /// The held copy of this id was refreshed.
    Refreshed(EntityId),
    /// It was not applied.
    Refused(Refusal),
    /// The intercept `by` caught it and applied `into` in its place (none for an empty entry);
    /// `blocked` when the intercept's mode stopped the original there.
    Intercepted {
        /// The intercept.
        by: EntityId,
        /// What it applied instead.
        into: Option<String>,
        /// Whether the original stopped there.
        blocked: bool,
    },
    /// A 0x5C applied its list, a 0x226 its pick (the steps after it) or a 0x1D4 its drop.
    Ran,
    /// A 0x11A asked for its spawn ([`Application::spawns`]).
    Spawn,
    /// A 0x220 set its holder's removal, unless one had.
    Timed,
}

/// One prefab an apply reached and what became of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// The prefab ([`prefab_key`]).
    pub prefab: String,
    /// 0 for the prefab asked for, one more for each intercept or 0x5C list it went through.
    pub depth: u8,
    /// What became of it.
    pub outcome: Outcome,
}

/// A spawn a 0x11A asked for, which `Instance::run_spawns` makes ([`crate::ability_entities`]): its
/// prefabs at the holder, the caster's.
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnRequest {
    /// The 0x11A effect's prefab.
    pub prefab: String,
    /// Where: its holder, or for a throw the trigger's that put it on another (`trigger`).
    pub holder: EntityId,
    /// Whose.
    pub caster: EntityId,
    /// The source the apply carried, kept for the record: no spawn reads it (ours; whether the
    /// exe's 0x11A hands it on is UNKNOWN).
    pub source: Option<i64>,
}

/// What one `apply` did (module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Application {
    /// Each prefab it reached, in order: the one asked for, then what an intercept applied in its
    /// place or a 0x5C's list, depth first; an intercepted effect of mode 0 or 5 shows twice, its
    /// interception and then its own outcome.
    pub steps: Vec<Step>,
    /// The spawns the 0x11A among them asked for.
    pub spawns: Vec<SpawnRequest>,
    /// What the players are told.
    pub events: Vec<Outgoing>,
}

impl Application {
    /// What became of the prefab asked for: its last step at depth 0.
    #[must_use]
    pub fn outcome(&self) -> Option<&Outcome> {
        self.steps
            .iter()
            .rev()
            .find(|step| step.depth == 0)
            .map(|step| &step.outcome)
    }
}

/// An instance's effects (module docs).
#[derive(Clone, Debug, Default)]
pub struct EffectStore {
    effects: BTreeMap<EntityId, Effect>,
    /// Each holder's effects, by id: [`EffectStore::on`] without a walk of every effect.
    by_holder: BTreeMap<EntityId, BTreeSet<EntityId>>,
    /// The damage over time's hits waiting to land: start hits from adds, end hits from ends,
    /// which the instance lands where it has its whole self (`dot`).
    hits: Vec<dot::EffectHit>,
    /// The triggers' fires waiting for the next tick (`trigger`).
    fires: Vec<trigger::Fire>,
    /// The dead holder whose own death trigger's effect applies now, live for that apply alone
    /// (`trigger`).
    mourned: Option<EntityId>,
    /// The holder the hit whose f16 applies now just killed, or a trigger's fire's dead target
    /// still placed (`trigger`), which takes that apply's drops alone (`Sim::takes_dead`).
    pub(crate) just_killed: Option<EntityId>,
    /// The replacements mode-2 intercepts queued at removals, each with how it is asked, applied
    /// as soon as an apply or the effects' tick may (`Sim::catch_removal`).
    caught: Vec<(Ask, String)>,
    /// The spawns those asked for at the effects' tick, which the tick makes with the others.
    pub(crate) spawns: Vec<SpawnRequest>,
    /// Whether the ends under way are a bulk end, which fires no mode 2 (module docs).
    bulk: bool,
    /// The cooldown watchers (0x2B0) added since the effects' last tick: each with whether its add
    /// found its cooldown running, so it applies its s1 at the next tick, and how many of its
    /// player's cooldown starts and completions came before it (`kinds`).
    watches: Vec<(EntityId, bool, usize)>,
    /// The scales by health (0x2BC) added since the effects' last tick, whose factor is first
    /// checked at the next (`scale`).
    growing: Vec<EntityId>,
    /// How many apply steps are under way, one inside another (`Sim::apply_step`).
    applying: u32,
    /// What the 0x2BC starts of the applies under way rewrote of their holders' sizes, told when
    /// the outermost ends (`scale`).
    reshaped: Vec<Outgoing>,
    /// The tier managers (0x37E) added since the last walk, each to walk from no tier to its
    /// holder's at the end of the periodic kinds' tick (`tiers`).
    managers_added: Vec<EntityId>,
    /// What the drains took of explorer players' health since the cave's tick last read it, each
    /// with its holder, in the order taken (`drain`; [`crate::geode::drain`]).
    drained: Vec<(EntityId, f64)>,
    /// The prefabs whose effects at spawn (0x140) the world's owner runs, not the engine: a cave's
    /// trap clouds ([`crate::geode::clouds`]) and blastflowers ([`crate::geode::flowers`]); none in
    /// any other world.
    pub(crate) held_births: Vec<String>,
    /// The entities of those prefabs born since the owner last read them, in birth order.
    pub(crate) born_held: Vec<EntityId>,
}

impl EffectStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Every held effect, in id order.
    pub fn iter(&self) -> impl Iterator<Item = &Effect> {
        self.effects.values()
    }

    /// The effects `holder` holds, in id order.
    pub fn on(&self, holder: EntityId) -> impl Iterator<Item = &Effect> {
        let held = self.by_holder.get(&holder).into_iter().flatten();
        held.filter_map(|id| self.effects.get(id))
    }

    /// The effect of id `id`.
    #[must_use]
    pub fn get(&self, id: EntityId) -> Option<&Effect> {
        self.effects.get(&id)
    }

    /// The effect of id `id`, to change.
    pub(crate) fn get_mut(&mut self, id: EntityId) -> Option<&mut Effect> {
        self.effects.get_mut(&id)
    }

    /// Holds `effect` as the effect of id `id`.
    fn insert(&mut self, id: EntityId, effect: Effect) {
        self.by_holder.entry(effect.holder).or_default().insert(id);
        if let Some(was) = self.effects.insert(id, effect) {
            self.unindex(id, was.holder);
        }
    }

    /// Takes the effect of id `id` out of the store.
    fn remove(&mut self, id: EntityId) -> Option<Effect> {
        let effect = self.effects.remove(&id)?;
        self.unindex(id, effect.holder);
        Some(effect)
    }

    /// Takes `id` out of `holder`'s index, unless the effect of `id` is still `holder`'s.
    fn unindex(&mut self, id: EntityId, holder: EntityId) {
        if self
            .effects
            .get(&id)
            .is_some_and(|effect| effect.holder == holder)
        {
            return;
        }
        if let Some(held) = self.by_holder.get_mut(&holder) {
            held.remove(&id);
            if held.is_empty() {
                self.by_holder.remove(&holder);
            }
        }
    }

    /// How many effects it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.effects.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }

    /// Makes the ends to come a bulk end or not (module docs): what it was.
    pub(crate) fn set_bulk(&mut self, bulk: bool) -> bool {
        std::mem::replace(&mut self.bulk, bulk)
    }

    /// Drops what mode-2 intercepts queued for `holder`, whose effects a bulk end took.
    pub(crate) fn forget_caught(&mut self, holder: EntityId) {
        self.caught.retain(|(ask, _)| ask.holder != holder);
    }

    /// What the drains took of explorer players' health since the last call, each with its holder,
    /// in the order taken (`drain`).
    pub(crate) fn take_drained(&mut self) -> Vec<(EntityId, f64)> {
        std::mem::take(&mut self.drained)
    }
}

impl Sim {
    /// Whether `holder` is a live holder of the instance: a player or a mob not dead, an ability
    /// entity of the holder store, or a dead one still held while its own death trigger's effect
    /// applies (`trigger`).
    pub(crate) fn live(&self, holder: EntityId) -> bool {
        self.ents.holder.contains_key(&holder)
            && (!self.ents.dead(holder) || self.effects.mourned == Some(holder))
    }

    /// Whether the dead holder of `ask` takes `found` all the same: the hit whose f16 this is just
    /// killed it, and `found` only drops ([`Sim::drops_only`]), so a kill still drops its candy and
    /// nothing else goes on the corpse or its player (INFERRED: the
    /// exe puts f16 on after the killing damage, FACT `FUN_140765e60`); a trigger's fire on it the
    /// same.
    fn takes_dead(&self, ask: Ask, found: &Prefab) -> bool {
        self.effects.just_killed == Some(ask.holder)
            && self.ents.holder.contains_key(&ask.holder)
            && self.drops_only(ask.caster, found)
    }

    /// Whether `found` cast by `caster` only drops: a drop, or a one-shot 0x5C that adds nothing to
    /// its holder nor sends its list to its owner.
    fn drops_only(&self, caster: EntityId, found: &Prefab) -> bool {
        let shown = shows(found) && self.ents.brain.contains_key(&caster);
        match found.effect.as_ref().map(|effect| &effect.detail) {
            Some(EffectDetail::Drop(_)) => true,
            Some(EffectDetail::Apply(list)) => {
                !list.held && !list.to_owner && list.delay <= 0.0 && !shown
            }
            _ => false,
        }
    }

    /// Whether `holder` holds `tag`, among its own prefab's tags or an effect's it holds (FACT
    /// `FUN_1407a2350`, as CanApply's check reads them): a projectile's pierce reads it
    /// (`crate::ability_entities`).
    pub(crate) fn holds_tag(&self, holder: EntityId, tag: &str) -> bool {
        has_tag(self.own_tags(holder), tag)
            || self
                .effects
                .on(holder)
                .any(|effect| has_tag(&effect.tags, tag))
    }

    /// The own prefab tags of the holder `holder` (module docs): a mob's or an ability entity's
    /// from its prefab (the tags store), none for a player, or for an entity outside the holder
    /// store but a stationary target, its own.
    fn own_tags(&self, holder: EntityId) -> &[String] {
        if !self.ents.holder.contains_key(&holder) && !self.ents.marker.contains_key(&holder) {
            return &[];
        }
        self.ents.tags.get(&holder).map_or(&[], Vec::as_slice)
    }

    /// Whether `holder`'s cooldown of the path `key` runs at `now`: a player's while it has time
    /// remaining (INFERRED for `FUN_14065c660`, module docs), a mob's until its end.
    fn cooling(&self, holder: EntityId, key: &str, now: Instant) -> bool {
        let mob_cooling = (self.ents.brain.get(&holder))
            .and_then(|mind| mind.cooling.get(key))
            .is_some_and(|until| now < *until);
        mob_cooling
            || self
                .player_of(holder)
                .is_some_and(|(_, player)| player.cooldowns().remaining(key) > 0.0)
    }

    /// CanApply of the effect `prefab` (at `key`) on `holder`, a live holder, at `now` (module
    /// docs).
    fn check(
        &self,
        holder: EntityId,
        key: &str,
        prefab: &Prefab,
        now: Instant,
    ) -> Result<(), Refusal> {
        let Some(effect) = &prefab.effect else {
            return Err(Refusal::Unknown);
        };
        let store = &self.effects;
        if effect.base.unique && store.on(holder).any(|other| other.prefab == key) {
            return Err(Refusal::Unique);
        }
        // The holder's tags are its own prefab's (FACT `FUN_1407a2200`) and its effects' (INFERRED,
        // ours: module docs).
        let own = self.own_tags(holder);
        if let Some(tag) = effect.base.immunity.iter().find(|tag| {
            has_tag(own, tag.as_str())
                || store
                    .on(holder)
                    .any(|other| has_tag(&other.tags, tag.as_str()))
        }) {
            return Err(Refusal::Immune(tag.clone()));
        }
        if self.cooling(holder, key, now) {
            return Err(Refusal::Cooldown);
        }
        if let Some(requirements) = &prefab.requirements
            && !self.meets_all(holder, requirements, now)
        {
            return Err(Refusal::Requirements);
        }
        let pvp_only = match &effect.detail {
            EffectDetail::Damage(damage) => damage.pvp_only,
            EffectDetail::SaveBlock { pvp_only } => *pvp_only,
            EffectDetail::Spawn(spawn) => spawn.flags[5],
            _ => false,
        };
        if pvp_only && !self.pvp {
            return Err(Refusal::PvpOnly);
        }
        if !effect.base.world_check && self.pvp {
            return Err(Refusal::PveOnly);
        }
        if matches!(effect.detail, EffectDetail::SlotSwap(_))
            && !prefab.refreshes.refreshable
            && store
                .on(holder)
                .any(|other| other.component == SLOT_SWAP_COMPONENT)
        {
            return Err(Refusal::SwapHeld);
        }
        Ok(())
    }

    /// Whether `holder`, or with f2 its owner, meets every one of `requirements` at `now`.
    pub(crate) fn meets_all(
        &self,
        holder: EntityId,
        requirements: &Requirements,
        now: Instant,
    ) -> bool {
        let owner = self.ents.owner.get(&holder).copied();
        self.meets_as((holder, owner), requirements, now)
    }

    /// [`Sim::meets_all`] for `holder` of `owner`, which may not be born yet (a minion's spawn
    /// mods, `crate::ability_entities`).
    pub(crate) fn meets_as(
        &self,
        (holder, owner): (EntityId, Option<EntityId>),
        requirements: &Requirements,
        now: Instant,
    ) -> bool {
        // Its controlling entity taken as its owner (INFERRED).
        let actor = match owner {
            Some(owner) if requirements.of_controller => owner,
            _ => holder,
        };
        (requirements.conditions.iter()).all(|condition| self.meets(actor, condition, now))
    }

    /// Whether `actor` meets `condition` ([`Condition`]): its power rank is its stat 25 as an
    /// integer (FACT `FUN_1408146d0`), a player's sheet's or the stats an entity holds, else 0, and
    /// a mode but the three FACT ones never holds (ours); its health share is its vitals' (FACT
    /// `FUN_140858730`) and its phase its mind's; its tags are its own and its effects'
    /// ([`Sim::holds_tag`]) and its bar's (module docs); a `setnone` holds where none of its own
    /// does, a `setall` where all do. Its zone is the adventure ground's where it stands at `now`
    /// ([`Sim::zone_at`]), none off one, its world type the instance's, and its pools a player's,
    /// or another holder's while it holds any (ours, as trvd makes a pool at its first change);
    /// its energy share a player's whole energy over its whole stat 3 (FACT `FUN_140857c50`), its
    /// mode too; its active class the client's number of a player's ([`Sim::class_number`]), its
    /// profession level a player's, through the vault route ([`crate::gearcraft::level`]), and its
    /// subclass's power rank and level a player's as it keeps them
    /// ([`crate::Registry::follow_subclass`]), never without a subclass.
    pub(crate) fn meets(&self, actor: EntityId, condition: &Condition, now: Instant) -> bool {
        match condition {
            Condition::PowerRank { low, high, mode } => {
                let rank = match self.player_of(actor) {
                    Some((_, player)) => player.stats.power_rank(),
                    None => self
                        .ents
                        .stats
                        .get(&actor)
                        .map_or(0, |stats| (stats.stat(POWER_RANK) + 0.5).floor() as i64),
                };
                in_band(*mode, *low, *high, rank)
            }
            Condition::EnergyPercent { low, high, mode } => {
                let Some((_, player)) = self.player_of(actor) else {
                    return false;
                };
                // Over the whole maximum: `FUN_1408c0f70` gives an int (compared as one at
                // 0x1406e5cc7).
                let most = player.energy_stats().max_integer();
                // Whole energies, far below 2^24: the conversions are exact.
                let share = player.energy_at(now).integer() as f32 / most as f32;
                most > 0 && in_band(*mode, *low, *high, share)
            }
            Condition::QuickSlotMode(modes) => self
                .player_of(actor)
                .is_some_and(|(_, player)| modes.contains(&player.mode)),
            Condition::HealthPercent { low, high, mode } => {
                let vitals = self.ents.vitals.get(&actor);
                let share = vitals.map_or(0.0, |vitals| (vitals.now() / vitals.max) as f32);
                in_band(*mode, *low, *high, share)
            }
            Condition::Phase(phase) => {
                let mind = self.ents.brain.get(&actor);
                mind.and_then(|mind| mind.ai.phase()) == Some(*phase)
            }
            Condition::Tags(tags) => {
                let player = self.player_of(actor).map(|(_, player)| player);
                let bar = player.map(|player| &player.bar);
                let abilities = &self.content.abilities;
                let on_bar = |tag: &str| {
                    let items = bar.into_iter().flatten();
                    let mut items = items.filter_map(|path| abilities.get(path));
                    items.any(|item| has_tag(&item.tags, tag))
                };
                // A player's worn progression upgrades' tags count too (INFERRED: the tier-3
                // baits' variants test the Depths' `trophy_bait_recipe_04_tag` and `_05_tag`,
                // which only those upgrades give; `crate::baits`).
                let worn = |tag: &str| {
                    player.is_some_and(|player| {
                        let worn = player.worn.iter();
                        let worn = worn.filter(|on| on.item == crate::abilities::PROGRESSION_WORN);
                        let paths = worn.map(|on| on.path.as_str());
                        crate::progression::wears_tag(&self.content.progression, paths, tag)
                    })
                };
                tags.iter()
                    .all(|tag| self.holds_tag(actor, tag) || on_bar(tag) || worn(tag))
            }
            // Fails closed over a class not read, which would hold under it.
            Condition::SetNone(inner) => {
                (inner.iter()).all(|inner| inner.is_read() && !self.meets(actor, inner, now))
            }
            Condition::SetAll(inner) => inner.iter().all(|inner| self.meets(actor, inner, now)),
            Condition::SetAny(inner) => inner.iter().any(|inner| self.meets(actor, inner, now)),
            Condition::ZoneTag(tags) => {
                let zone = self.at(actor, now).and_then(|at| self.zone_at(at));
                tags.is_empty()
                    || zone.is_some_and(|zone| {
                        let mut own = zone.tags.iter();
                        own.any(|own| tags.iter().any(|tag| own.eq_ignore_ascii_case(tag)))
                    })
            }
            Condition::ZoneLevel { low, high, mode } => {
                let zone = self.at(actor, now).and_then(|at| self.zone_at(at));
                let level = zone.map(|zone| i64::from(zone.level.get()));
                level.is_some_and(|level| in_band(*mode, *low, *high, level))
            }
            Condition::WorldType { only, never } => {
                crate::requirements::world_type_allows(only, never, self.world_type)
            }
            Condition::Fuel {
                kind,
                low,
                high,
                mode,
            } => {
                let pools = self.player_of(actor).is_some() || self.fuel.holds(actor);
                let Some(kind) = u32::try_from(*kind).ok().filter(|_| pools) else {
                    return false;
                };
                let amount = self.fuel.amount(actor, kind).trunc();
                in_band(*mode, *low, *high, amount)
            }
            Condition::ActiveClass(classes) => self
                .class_number(actor)
                .is_some_and(|class| classes.contains(&class)),
            Condition::Profession {
                profession,
                low,
                high,
                mode,
            } => self.player_of(actor).is_some_and(|(_, player)| {
                let route = self.content.data.vault_route();
                let level = crate::gearcraft::level(&self.content, player, *profession, route);
                crate::gearcraft::in_level_band(*mode, *low, *high, level)
            }),
            Condition::SubclassPowerRank { .. } | Condition::SubclassLevel { .. } => {
                let standing = self.player_of(actor);
                let standing = standing.and_then(|(_, player)| player.subclass_standing);
                crate::subclass::Standing::holds(standing, condition).unwrap_or(false)
            }
            Condition::Always => true,
            Condition::Other(_) => false,
        }
    }
}

/// The start of `path`'s cooldown in `cooldowns` for `seconds` with one charge, without its ready
/// sound when `silent` ([`Cooldowns::start`]).
fn start_one(cooldowns: &mut Cooldowns, path: &str, seconds: f32, silent: bool) -> Option<Started> {
    let sound = if silent { "" } else { START_SOUND };
    cooldowns.start(path, f64::from(seconds), "", sound, 1, NO_REDUCTION)
}

/// Whether `tags` hold `tag`, compared without case (ours).
pub(crate) fn has_tag(tags: &[String], tag: &str) -> bool {
    tags.iter().any(|held| held.eq_ignore_ascii_case(tag))
}

/// When an effect of `base` started at `start` ends on a holder that is a player or not (module
/// docs); `None` for never.
pub(crate) fn end_of(base: &EffectBase, on_player: bool, start: Instant) -> Option<Instant> {
    let mut seconds = f64::from(base.duration) * f64::from(base.factor);
    if on_player {
        seconds *= f64::from(base.player_factor);
    }
    if !(seconds.is_finite() && seconds >= 0.0) {
        return None;
    }
    Duration::try_from_secs_f64(seconds)
        .ok()
        .and_then(|duration| start.checked_add(duration))
}

/// The stat mods of an effect prefab's kind, 0x110's, 0x106's or 0x230's.
fn stat_effect(prefab: &Prefab) -> Option<&StatEffect> {
    match &prefab.effect.as_ref()?.detail {
        EffectDetail::Stats(stats)
        | EffectDetail::Shield { stats, .. }
        | EffectDetail::ForcedUse { stats, .. } => Some(stats),
        _ => None,
    }
}

/// Whether `value` lies in a condition's band: at least `low` in `mode` 0, at most `high` in 1,
/// between them in 2, never in another; the one reading of a band, a gearcraft's too
/// ([`crate::gearcraft::Subject::meets`]).
pub(crate) fn in_band<T: PartialOrd>(mode: i64, low: T, high: T, value: T) -> bool {
    match mode {
        0 => value >= low,
        1 => value <= high,
        2 => (low..=high).contains(&value),
        _ => false,
    }
}

/// The entry of `random` a draw `unit` in `[0, 1)` picks (FACT `FUN_140832690`): the first whose
/// weight, with those of the positive ones before it, passes `unit` of the whole list's; else the
/// last. `None` for no entries.
pub(crate) fn pick_entry(random: &RandomEffect, unit: f32) -> Option<&str> {
    let (last, _) = random.entries.last()?;
    let total: f32 = random.entries.iter().map(|(_, weight)| weight).sum();
    let mut roll = unit * total;
    let picked = random.entries.iter().find(|(_, weight)| {
        *weight > 0.0 && {
            roll -= weight;
            roll <= 0.0
        }
    });
    Some(picked.map_or(last, |(path, _)| path))
}

/// The source, f4, of the mods `stats` of the effect `effect` on `holder`: the holder when s1.f9
/// says so, else the effect (FACT `FUN_1408f1fe0`; OBSERVED, the note's section 3.6).
pub(crate) fn mods_source(stats: &StatEffect, holder: EntityId, effect: EntityId) -> EntityId {
    if stats.holder_is_source {
        holder
    } else {
        effect
    }
}

/// Whether the effect `prefab` would pass CanApply on `holder`, a live holder of the instance at
/// `now` (module docs): its uniqueness, its immunity tags against the holder's, the holder's
/// cooldown for its path. Its intercepts are not asked, nor is a refresh: the client's 0x10E asks
/// CanApply alone of each of its f2 effects on the caster (FACT `FUN_140742080`). The caster takes
/// no part in CanApply's checks (FACT, the note's section 3.6); it is taken for the requirements
/// component 0x1DE, which is not read (UNKNOWN). `false` for a prefab the content does not hold as
/// an effect, or a holder that is not a live one of the instance.
pub(crate) fn can_apply(
    instance: &Instance,
    holder: EntityId,
    _caster: EntityId,
    prefab: &str,
    now: Instant,
) -> bool {
    let sim = &instance.sim;
    let key = prefab_key(prefab);
    let Some(found) = sim.content.prefabs.get(&key) else {
        return false;
    };
    sim.live(holder) && sim.check(holder, &key, found, now).is_ok()
}

/// Why the effect `prefab` would not pass CanApply on `holder`, a live holder of the instance at
/// `now` ([`can_apply`]), with the failure texts of its requirements' conditions that fail, in
/// their order, empty ones left out: what a 0x31C use's `OnBlocked` names (FACT `FUN_140735250`
/// for the item's own requirements; INFERRED for its effects', whose reason `FUN_1406bc350` takes
/// from the effect's kind); `None` when it would pass.
pub(crate) fn use_refusal(
    instance: &Instance,
    holder: EntityId,
    prefab: &str,
    now: Instant,
) -> Option<(Refusal, Vec<String>)> {
    let sim = &instance.sim;
    let key = prefab_key(prefab);
    let Some(found) = sim.content.prefabs.get(&key) else {
        return Some((Refusal::Unknown, Vec::new()));
    };
    if !sim.live(holder) {
        return Some((Refusal::NoHolder, Vec::new()));
    }
    let refusal = sim.check(holder, &key, found, now).err()?;
    let mut texts = Vec::new();
    if refusal == Refusal::Requirements
        && let Some(requirements) = &found.requirements
    {
        let owner = sim.ents.owner.get(&holder).copied();
        let actor = match owner {
            Some(owner) if requirements.of_controller => owner,
            _ => holder,
        };
        let conditions = requirements.conditions.iter();
        for (condition, text) in conditions.zip(&found.requirement_texts) {
            if !text.is_empty() && !sim.meets(actor, condition, now) {
                texts.push(text.clone());
            }
        }
    }
    Some((refusal, texts))
}

/// Who an apply is for: its holder, its caster and its source, which every step it reaches keeps,
/// and which held copy of the prefab it refreshes.
#[derive(Clone, Copy, Debug)]
struct Ask {
    holder: EntityId,
    caster: EntityId,
    source: Option<i64>,
    refresh: Refresh,
    /// The held 0x5C whose child each effect it adds is.
    parent: Option<EntityId>,
}

/// Which held copy of the same prefab an apply refreshes (module docs).
#[derive(Clone, Copy, Debug)]
enum Refresh {
    /// One from the same caster: every apply but the two below.
    Caster,
    /// One from the same caster or with the same source: an item's own cast
    /// ([`Sim::apply_item_cast`]).
    Source,
    /// None, so each worn item holds its own copy ([`Sim::apply_worn`]).
    Never,
    /// None, and a copy from the same caster stays as it is: a 0x108's fire by its own shape, or a
    /// mob's (`periodic`).
    Keep,
}

impl Sim {
    /// Applies the effect `prefab` to `holder`, cast by `caster` with the source `source` (section
    /// 0 f1, as the caller has it), as `via` says, at `now` (module docs): what became of it and of
    /// what it led to, and what the players are told, the start hits of the damage over time it
    /// added and what those led to among it: their events and their f16's spawns, not their f16's
    /// steps.
    pub(crate) fn apply(
        &mut self,
        (holder, caster, source): (EntityId, EntityId, Option<i64>),
        prefab: &str,
        via: Via,
        now: Instant,
    ) -> Application {
        let ask = Ask {
            holder,
            caster,
            source,
            refresh: Refresh::Caster,
            parent: None,
        };
        self.apply_asked(ask, prefab, via, now)
    }

    /// [`Sim::apply`] of what `ask` names.
    fn apply_asked(&mut self, ask: Ask, prefab: &str, via: Via, now: Instant) -> Application {
        let mut application = Application::default();
        self.apply_step(ask, prefab, via, now, 0, &mut application);
        // The start hits of the damage over time it added land at once, with what they
        // lead to: their events, and the spawns their f16 asks for.
        let landed = self.land_effect_hits(now);
        application.events.extend(landed.events);
        application.spawns.extend(landed.spawns);
        application
    }

    /// One apply's step (module docs), recursing through intercepts and 0x5C lists; the outermost
    /// tells at its end what the 0x2BC starts under it rewrote (`scale`).
    fn apply_step(
        &mut self,
        ask: Ask,
        prefab: &str,
        via: Via,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) {
        self.effects.applying += 1;
        self.apply_step_in(ask, prefab, via, now, depth, out);
        self.effects.applying -= 1;
        if self.effects.applying == 0 {
            out.events.append(&mut self.effects.reshaped);
        }
    }

    /// [`Sim::apply_step`]'s own work.
    fn apply_step_in(
        &mut self,
        ask: Ask,
        prefab: &str,
        via: Via,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) {
        let key = prefab_key(prefab);
        let step = |outcome| Step {
            prefab: key.clone(),
            depth,
            outcome,
        };
        if depth > MAX_DEPTH || out.steps.len() >= MAX_STEPS {
            out.steps.push(step(Outcome::Refused(Refusal::TooDeep)));
            return;
        }
        let content = Arc::clone(&self.content);
        let Some(found) = content.prefabs.get(&key).filter(|found| {
            found.effect.is_some() || found.sets_removal.is_some() || found.objective.is_some()
        }) else {
            out.steps.push(step(Outcome::Refused(Refusal::Unknown)));
            return;
        };
        if !self.live(ask.holder) && !self.takes_dead(ask, found) {
            out.steps.push(step(Outcome::Refused(Refusal::NoHolder)));
            return;
        }
        // What it asks of a player holder's objectives goes to the world host; a 0x854 or 0x856
        // is no more than that (module docs).
        let asks = found.objective.as_ref();
        if found.effect.is_none()
            && let Some(change) = asks
        {
            out.events
                .extend(self.objective_changed(ask.holder, change));
            out.steps.push(step(Outcome::Ran));
            return;
        }
        let Some(effect) = &found.effect else {
            // A 0x220, which has no effect base to intercept or check.
            self.set_removal(ask.holder, found.sets_removal.unwrap_or(-1.0), now);
            self.push_step(ask.holder, found, step(Outcome::Timed), now, out);
            return;
        };
        if !has_tag(&found.tags, NOT_INTERCEPTABLE)
            && self.intercept(ask, &key, via, now, depth, out)
        {
            return;
        }
        if let Err(refusal) = self.check(ask.holder, &key, found, now) {
            trace!(holder = %ask.holder, prefab = %key, ?refusal, "an effect refused");
            out.steps.push(step(Outcome::Refused(refusal)));
            return;
        }
        if let Some(change) = asks {
            out.events
                .extend(self.objective_changed(ask.holder, change));
        }
        match &effect.detail {
            EffectDetail::Apply(list) if !list.held => {
                // A delayed one is held until its list goes on (module docs).
                if list.delay > 0.0 {
                    let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                    self.time_list(id, list.delay, now);
                    self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                    return;
                }
                // A mob's with a shape the players see is held, and told, for two ticks (module
                // docs).
                if shows(found) && self.ents.brain.contains_key(&ask.caster) {
                    let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                    if let Some(added) = self.effects.get_mut(id) {
                        added.end = Some(now + TOLD_HOLD);
                    }
                    self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                } else {
                    self.push_step(ask.holder, found, step(Outcome::Ran), now, out);
                }
                let Some(holder) = self.list_holder(ask.holder, list) else {
                    return;
                };
                let ask = Ask { holder, ..ask };
                for next in &list.effects {
                    self.apply_step(ask, next, Via::Applier, now, depth + 1, out);
                }
                return;
            }
            EffectDetail::Random(random) => {
                // A mob's with a shape the players see is held, and told, for a tick (module
                // docs).
                if shows(found) && self.ents.brain.contains_key(&ask.caster) {
                    let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                    if let Some(added) = self.effects.get_mut(id) {
                        added.end = Some(now + TOLD_TICK);
                    }
                    self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                } else {
                    self.push_step(ask.holder, found, step(Outcome::Ran), now, out);
                }
                if let Some(entry) = self.pick_entry(random) {
                    self.apply_step(ask, entry, Via::Hit, now, depth + 1, out);
                }
                return;
            }
            EffectDetail::RandomListener(random) => {
                self.push_step(ask.holder, found, step(Outcome::Ran), now, out);
                if let Some(entry) = self.draw_listener(ask.holder, random) {
                    self.apply_step(ask, &entry, Via::Hit, now, depth + 1, out);
                }
                return;
            }
            EffectDetail::Once(applies) => {
                self.push_step(ask.holder, found, step(Outcome::Ran), now, out);
                let caster = self.cast_by(ask.holder, applies);
                let once = Ask { caster, ..ask };
                self.apply_step(once, &applies.effect, Via::of(applies), now, depth + 1, out);
                return;
            }
            EffectDetail::Drop(drop) => {
                self.push_step(ask.holder, found, step(Outcome::Ran), now, out);
                out.events
                    .extend(self.drop_pickups((ask.holder, ask.caster), drop, now));
                return;
            }
            EffectDetail::Spawn(_) => {
                self.push_step(ask.holder, found, step(Outcome::Spawn), now, out);
                // A mob's with attachment effects or a sound is held, and told, for two ticks
                // (module docs).
                let told = TOLD_SPAWNER.iter().any(|&kind| found.has(kind));
                if self.ents.brain.contains_key(&ask.caster) && told {
                    let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                    if let Some(added) = self.effects.get_mut(id) {
                        added.end = Some(now + TOLD_HOLD);
                    }
                }
                out.spawns.push(SpawnRequest {
                    prefab: key.clone(),
                    holder: ask.holder,
                    caster: ask.caster,
                    source: ask.source,
                });
                return;
            }
            EffectDetail::Heal { heal, resets_save } => {
                // Gone once it healed, so never refreshed: added, told and ended at once.
                let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                if let Some(added) = self.effects.get_mut(id) {
                    added.end = Some(now);
                }
                self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                let healer = if ask.caster == NO_CASTER {
                    ask.holder
                } else {
                    ask.caster
                };
                for (holder, path) in [(ask.holder, &heal.on_target), (healer, &heal.on_healer)] {
                    if !path.is_empty() {
                        self.apply_step(Ask { holder, ..ask }, path, Via::Hit, now, depth + 1, out);
                    }
                }
                out.events.extend(self.heal(ask.holder, healer, heal, now));
                if *resets_save {
                    out.events.extend(self.rearm_save(ask.holder));
                }
                return;
            }
            EffectDetail::UseSlot { slot_type } => {
                self.push_step(ask.holder, found, step(Outcome::Ran), now, out);
                self.use_slot(ask.holder, *slot_type, now, depth, out);
                return;
            }
            EffectDetail::Animation(play) => {
                let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                if let Some(added) = self.effects.get_mut(id) {
                    added.end = Some(now);
                }
                self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                if play.mode == GRAPH_MODE {
                    self.play(ask.holder, &play.state, now);
                }
                return;
            }
            EffectDetail::Fuel { kind, amount } => {
                // The official event goes before the frame's update of the add (OBSERVED).
                out.events
                    .extend(self.change_fuel(ask.holder, *kind, *amount, now));
                let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                if let Some(added) = self.effects.get_mut(id) {
                    added.end = Some(now);
                }
                self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                return;
            }
            EffectDetail::Absorb(absorb) => {
                let receiver = self.absorber(ask, absorb.to_parent);
                if absorb.amount > 0.0 && absorb.kind > 0 && self.holds_pools(receiver) {
                    let gained = self.change_fuel(receiver, absorb.kind, absorb.amount, now);
                    out.events.extend(gained);
                }
                let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                if let Some(added) = self.effects.get_mut(id) {
                    added.end = Some(now);
                }
                if absorb.removes && self.ents.owner.contains_key(&ask.holder) {
                    self.ents.remove_by(ask.holder, now + ABSORB_REMOVAL);
                }
                self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                return;
            }
            EffectDetail::Renew(renew) => {
                out.events
                    .extend(self.renew(ask.holder, &renew.effects, now));
                let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                if let Some(added) = self.effects.get_mut(id) {
                    added.end = Some(now);
                }
                self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                return;
            }
            EffectDetail::Remove(remove) => {
                self.push_step(ask.holder, found, step(Outcome::Ran), now, out);
                // Its paths in turn, each removal's mode 2 before the next (module docs).
                for path in &remove.paths {
                    let first = self.effects.on(ask.holder).find(|e| e.prefab == *path);
                    if let Some(first) = first.map(|effect| effect.id) {
                        self.end_effect(first, true, &mut out.events);
                        self.run_caught(now, depth + 1, out);
                    }
                }
                let tagged =
                    |effect: &&Effect| remove.tags.iter().any(|t| has_tag(&effect.tags, t));
                let ends = self.effects.on(ask.holder).filter(tagged);
                let ends = ends.map(|effect| effect.id).collect();
                out.events.extend(self.end_effects(ends, true));
                self.run_caught(now, depth + 1, out);
                return;
            }
            EffectDetail::CooldownChange(change) => {
                let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                out.events.extend(self.change_cooldowns(ask.holder, change));
                return;
            }
            EffectDetail::SlotCooldown(cooldown) => {
                let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                if !self.quiet_slots {
                    out.events.extend(self.start_slots(ask.holder, cooldown));
                }
                return;
            }
            EffectDetail::Aura(aura) => {
                // A held copy refuses a new one, and the 0x108 that applied it keeps it (`aura`).
                let refuses = |held: &Effect| {
                    held.prefab == key && (!aura.one_per_caster || held.caster == ask.caster)
                };
                if self.effects.on(ask.holder).any(refuses) {
                    out.steps.push(step(Outcome::Refused(Refusal::Held)));
                    return;
                }
                let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
                self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
                let child = Ask {
                    parent: Some(id),
                    ..ask
                };
                self.apply_list(child, &aura.list, now, depth, out);
                return;
            }
            _ => {}
        }
        // A mob's cast refreshes by its base's rule alone, and so does a player's chain's, its
        // item casts too, but where it never ends and a refresh loses no work (module docs).
        let (by_mob, rule) = (self.ents.brain.contains_key(&ask.caster), found.refreshes);
        // A held one: a one-shot one with a delay was added above.
        let delayed = matches!(&effect.detail, EffectDetail::Apply(list) if list.delay > 0.0);
        let lasting = effect.base.duration < 0.0
            && !rule.refreshable
            && !delayed
            && !matches!(effect.detail, EffectDetail::ShapedHit(_));
        let players = matches!(ask.refresh, Refresh::Source)
            || (matches!(ask.refresh, Refresh::Caster)
                && self.player_of(root_of(&self.ents, ask.caster)).is_some());
        let by_rule = players && !lasting;
        let own = |other: &Effect| {
            other.caster == ask.caster
                || (matches!(ask.refresh, Refresh::Source) && other.source == ask.source)
        };
        // Fuel tiers start again whoever cast the held copy, but a worn item's go on, and a leech
        // and an intercept refresh by their own rules (module docs).
        let worn = matches!(ask.refresh, Refresh::Never);
        let tiers = matches!(effect.detail, EffectDetail::FuelTiers(_)) && !worn;
        let leech = matches!(effect.detail, EffectDetail::Leech(_)) && !worn;
        let intercept = match &effect.detail {
            EffectDetail::Intercept(intercept) if !worn => Some(intercept.own_caster),
            _ => None,
        };
        // A held copy whose live parent takes it along at its end (`Sim::takes_along`).
        let taken = |other: &Effect| {
            let parent = other.parent.and_then(|parent| self.effects.get(parent));
            parent.is_some_and(|parent| self.takes_along(&parent.prefab))
        };
        let held_copy = self.effects.on(ask.holder).find(|other| {
            other.prefab == key
                && match (ask.refresh, intercept) {
                    _ if tiers || leech => true,
                    (_, Some(own_caster)) => {
                        rule.refreshable && (!own_caster || other.caster == ask.caster)
                    }
                    _ if by_mob => rule.lets(other.refreshes, other.caster == ask.caster),
                    // A delayed copy whose list went on loses nothing.
                    _ if by_rule => {
                        let fired = delayed && other.state.next_fire.is_none();
                        (fired && own(other)) || rule.lets(other.refreshes, own(other))
                    }
                    _ if players => own(other) && (other.parent == ask.parent || !taken(other)),
                    (Refresh::Caster | Refresh::Keep, _) => other.caster == ask.caster,
                    (Refresh::Source, _) => own(other),
                    (Refresh::Never, _) => false,
                }
        });
        let held_copy = held_copy.map(|other| other.id);
        let keeps = matches!(ask.refresh, Refresh::Keep) && !(by_mob && rule.refreshable);
        let held = |other: &Effect| other.prefab == key && other.caster == ask.caster;
        if keeps && self.effects.on(ask.holder).any(held) {
            out.steps.push(step(Outcome::Refused(Refusal::Held)));
            return;
        }
        if let Some(id) = held_copy {
            // A leech its base lets no refresh is only renewed (module docs).
            match self.effects.get_mut(id) {
                Some(held) if leech && !rule.lets(held.refreshes, own(held)) => {
                    held.state.leeched = false;
                }
                _ => self.refresh_effect(id, ask.source, &effect.base, now, &mut out.events),
            }
            self.push_step(ask.holder, found, step(Outcome::Refreshed(id)), now, out);
            // A held 0x5C applies its list at each apply, and fuel tiers start again (module docs).
            match &effect.detail {
                EffectDetail::Apply(list) => {
                    let child = Ask {
                        parent: Some(id),
                        ..ask
                    };
                    self.apply_list(child, list, now, depth, out);
                }
                EffectDetail::FuelTiers(_) => self.restart_tiers(id, now, &mut out.events),
                _ => {}
            }
            return;
        }
        let id = self.add_effect(ask, &key, found, via, now, &mut out.events);
        self.push_step(ask.holder, found, step(Outcome::Added(id)), now, out);
        // A mob's fire: one a mob cast, or a ranked mob's own 0x108 cast by no one once its owner
        // went (`Sim::cast_by`).
        let fired_by = ask.parent.and_then(|fire| self.effects.get(fire));
        let mob_fire =
            by_mob || fired_by.is_some_and(|fire| self.ents.brain.contains_key(&fire.holder));
        if keeps && mob_fire && matches!(effect.detail, EffectDetail::Damage(_)) {
            self.hold_copy(id, &effect.base, now);
        }
        match &effect.detail {
            EffectDetail::Apply(list) => {
                let child = Ask {
                    parent: Some(id),
                    ..ask
                };
                self.apply_list(child, list, now, depth, out);
            }
            EffectDetail::ShapedHit(shaped) => self.shaped_hit(id, shaped, now, depth + 1, out),
            // A timer due at its add fires inside it, as the exe's start does (`periodic`).
            _ if self.due(id, now) => self.fire_timer(id, now, depth + 1, out),
            _ => {}
        }
    }

    /// Pushes `step`, what became of `found` on `holder` at `now`: one that landed (added,
    /// refreshed, ran, spawned or timed) starts the holder's cooldown of its path (module docs).
    fn push_step(
        &mut self,
        holder: EntityId,
        found: &Prefab,
        step: Step,
        now: Instant,
        out: &mut Application,
    ) {
        let lands = matches!(
            step.outcome,
            Outcome::Added(_)
                | Outcome::Refreshed(_)
                | Outcome::Ran
                | Outcome::Spawn
                | Outcome::Timed
        );
        if lands {
            self.cool(holder, (&step.prefab, found), now, true, &mut out.events);
        }
        out.steps.push(step);
    }

    /// The start at `now` of `holder`'s cooldown of the path `key` for `found`'s base f9, where
    /// it is above 0 (module docs): a brain holder's until its end, else a player's 0x112 entry,
    /// with its ready sound when `sounded` (`leech`).
    fn cool(
        &mut self,
        holder: EntityId,
        (key, found): (&str, &Prefab),
        now: Instant,
        sounded: bool,
        events: &mut Vec<Outgoing>,
    ) {
        let cools = Duration::try_from_secs_f32(found.apply_cooldown).ok();
        let Some(cools) = cools.filter(|cools| !cools.is_zero()) else {
            return;
        };
        if let Some(mind) = self.ents.brain.get_mut(&holder) {
            mind.cooling.insert(key.to_owned(), now + cools);
        } else {
            events.extend(self.start_path(holder, key, found, sounded));
        }
    }

    /// The list of the held 0x5C `ask.parent` at `now`, each effect its child: applied at once, or
    /// with a delay timed for `periodic` (module docs); the rest not once a child ended it (ours).
    fn apply_list(
        &mut self,
        ask: Ask,
        list: &ApplyEffects,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) {
        match ask.parent {
            Some(id) if list.delay > 0.0 => self.time_list(id, list.delay, now),
            _ => {
                let Some(holder) = self.list_holder(ask.holder, list) else {
                    return;
                };
                let ask = Ask { holder, ..ask };
                for next in &list.effects {
                    if ask.parent.is_some_and(|id| self.effects.get(id).is_none()) {
                        break;
                    }
                    self.apply_step(ask, next, Via::Applier, now, depth + 1, out);
                }
            }
        }
    }

    /// Who the 0x5C `list` that `holder` holds applies its list to (module docs): `holder`, or
    /// with s1.f4 its owner, none without one.
    pub(crate) fn list_holder(&self, holder: EntityId, list: &ApplyEffects) -> Option<EntityId> {
        if list.to_owner {
            self.ents.owner.get(&holder).copied()
        } else {
            Some(holder)
        }
    }

    /// Times the list of the delayed 0x5C `id`, added or refreshed at `now`: `delay` seconds on,
    /// or at its end if that comes first (module docs).
    fn time_list(&mut self, id: EntityId, delay: f64, now: Instant) {
        let Some(effect) = self.effects.get_mut(id) else {
            return;
        };
        let age = Duration::try_from_secs_f64(delay).ok();
        let age = age.and_then(|age| now.checked_add(age));
        effect.state.next_fire = age.into_iter().chain(effect.end).min();
    }

    /// The entry of `random` the dice pick ([`pick_entry`]).
    fn pick_entry<'a>(&mut self, random: &'a RandomEffect) -> Option<&'a str> {
        pick_entry(random, self.dice.unit())
    }

    /// `change` on the cooldowns of `holder`, a player or nothing (module docs): its owner told of
    /// what still has time remaining; what ran out waits for the tick's wrap.
    fn change_cooldowns(&mut self, holder: EntityId, change: &CooldownChange) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let Some(session) = self.player_of(holder).map(|(session, _)| session) else {
            return Vec::new();
        };
        let Some(player) = self.players.get_mut(&session) else {
            return Vec::new();
        };
        let covers = |path: &str| {
            let slot = content.abilities.get(path).and_then(|use_| use_.slot_type);
            slot.is_some_and(|slot| change.covers(slot))
        };
        let paths: Vec<String> = player
            .cooldowns()
            .iter()
            .map(|(path, _)| path.to_owned())
            .filter(|path| covers(path))
            .collect();
        let cooldowns = player.cooldowns_mut();
        let (add, multiply) = (f64::from(change.add), f64::from(change.multiply));
        let mut events = Vec::new();
        for path in paths {
            let left = cooldowns.change(&path, add, multiply, change.may_lengthen);
            if let Some(remaining) = left.filter(|remaining| *remaining > 0.0) {
                let event = WorldEvent::CooldownChanged {
                    player: holder,
                    path,
                    remaining,
                    charges: None,
                };
                events.push(Outgoing::new(session, event));
            }
        }
        events
    }

    /// Whether `holder` holds a 0x17A that sets a bit at `now`, which no hit takes anything of
    /// (FACT `FUN_1408bfb90`: no damage lands while +0x590 is not 0).
    pub(crate) fn immune(&self, holder: EntityId, now: Instant) -> bool {
        let content = &self.content;
        let held = self.effects.on(holder);
        let mut held = held.filter(|held| held.end.is_none_or(|end| end > now));
        held.any(|held| {
            let effect = content
                .prefabs
                .get(&held.prefab)
                .and_then(|p| p.effect.as_ref());
            matches!(effect.map(|e| &e.detail), Some(EffectDetail::Immunity { bits }) if *bits != 0)
        })
    }

    /// The starts of the 0x322 `cooldown` on `holder`'s bar, a player's or nothing (module docs):
    /// at each of its slot types, each item bound there that is not cooling down starts for its
    /// seconds with one charge, silent under [`SILENT`]; its owner told of each.
    fn start_slots(&mut self, holder: EntityId, cooldown: &SlotCooldown) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let Some(session) = self.player_of(holder).map(|(session, _)| session) else {
            return Vec::new();
        };
        let Some(player) = self.players.get_mut(&session) else {
            return Vec::new();
        };
        let bar: Vec<&AbilityUse> = (player.bar.iter())
            .filter_map(|path| content.abilities.get(path))
            .collect();
        let mut events = Vec::new();
        for slot in cooldown.slot_types() {
            for item in bar.iter().filter(|item| item.slot_type == Some(slot)) {
                if !player.cooldowns().ready(&item.path) {
                    continue;
                }
                let silent = has_tag(&item.tags, SILENT);
                let cooldowns = player.cooldowns_mut();
                let started = start_one(cooldowns, &item.path, cooldown.seconds, silent);
                events.extend(started.map(|started| Outgoing::new(session, started.told(holder))));
            }
        }
        events
    }

    /// A 0x234's apply on `holder`, a player's or nothing, at `now` (FACT `FUN_1407b5340` →
    /// `FUN_1407430e0`; [`crate::flask`]): the drinkable item its bar binds at `slot_type` is used
    /// as its 0x10E runs, with no CanBegin and no animation: one charge consumed, none at 0, then
    /// its f2 effects on as its self-cast's ([`crate::abilities`]). Its use cooldown, the 0x10E f3
    /// after a `data/tuning.yaml` row, is checked and started only above 0 (ours): at
    /// every file's 0 none is, as the exe, so the 5 s equip entry of the same path
    /// never stops an automatic drink; while a row sets one, that entry holds the drink too.
    fn use_slot(
        &mut self,
        holder: EntityId,
        slot_type: i64,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) {
        let content = Arc::clone(&self.content);
        let abilities = &content.abilities;
        let Some((session, player)) = self.player_of(holder) else {
            return;
        };
        let bar = player.bar.iter().filter_map(|path| abilities.get(path));
        let mut bound = bar.filter(|item| item.slot_type == Some(slot_type));
        let Some(item) = bound.find(|item| abilities.drinkable(&item.path)) else {
            return;
        };
        let UseKind::SelfCast(cast) = &item.kind else {
            return;
        };
        let cooldown = cast.cooldown_with(&item.modifiers);
        // The id of the bar item, which a self-cast's effects take as their source.
        let worn = player.worn.iter().find(|worn| worn.path == item.path);
        let id = worn.map(|worn| worn.item);
        if cooldown > 0.0 && !player.cooldowns().ready(&item.path) {
            trace!(%holder, "a slot use while its item cools down; nothing drunk");
            return;
        }
        if !self.consume(holder, &item.path, now, depth, out) {
            return;
        }
        if cooldown > 0.0
            && let Some(player) = self.players.get_mut(&session)
        {
            let (vfx, sound) = (&cast.cooldown_vfx, &cast.cooldown_sound);
            let charges = i32::try_from(cast.charges).unwrap_or(i32::MAX);
            let started = (player.cooldowns_mut()).start(
                &item.path,
                cooldown,
                vfx,
                sound,
                charges,
                NO_REDUCTION,
            );
            out.events
                .extend(started.map(|started| Outgoing::new(session, started.told(holder))));
        }
        // The id's eight bytes as they are.
        let ask = match id {
            Some(id) if !cast.field_20 => Ask {
                holder,
                caster: EntityId(id),
                source: Some(crate::abilities::ITEM_CAST_SOURCE),
                refresh: Refresh::Source,
                parent: None,
            },
            _ => Ask {
                holder,
                caster: holder,
                source: id.map(|id| id as i64),
                refresh: Refresh::Caster,
                parent: None,
            },
        };
        for effect in &cast.effects {
            self.apply_step(ask, effect, Via::Applier, now, depth + 1, out);
        }
    }

    /// [`WorldEvent::ObjectiveChanged`] of `change` to `holder`'s player; nothing for another
    /// holder.
    fn objective_changed(
        &self,
        holder: EntityId,
        change: &libretrv_content::tables::ObjectiveChange,
    ) -> Option<Outgoing> {
        let session = *self.ents.session.get(&holder)?;
        let event = WorldEvent::ObjectiveChanged {
            player: holder,
            change: change.clone(),
        };
        Some(Outgoing::new(session, event))
    }

    /// The start of `holder`'s cooldown of the path `key`, a player's or nothing, at an apply of
    /// `found` that landed, whose base f9 is above 0 (module docs): for f9 seconds with one charge,
    /// silent under [`SILENT`] or without `sounded`, its owner told (FACT `FUN_14065ccf0`; INFERRED
    /// the add).
    fn start_path(
        &mut self,
        holder: EntityId,
        key: &str,
        found: &Prefab,
        sounded: bool,
    ) -> Option<Outgoing> {
        let session = *self.ents.session.get(&holder)?;
        let player = self.players.get_mut(&session)?;
        let cooldowns = player.cooldowns_mut();
        let silent = !sounded || has_tag(&found.tags, SILENT);
        let started = start_one(cooldowns, key, found.apply_cooldown, silent)?;
        Some(Outgoing::new(session, started.told(holder)))
    }

    /// Who casts what `applies` puts on for `holder`: its owner, or itself without one, else no
    /// one (FACT `FUN_1406c22a0`; [`libretrv_content::tables::Applies::by_holder`]). A ranked mob,
    /// which a mob's chain bears with its owner's stats, casts in its owner's name while the owner
    /// is in the world, and no one's after (OBSERVED 103-463 capture: the Sawblade's
    /// touch named the Daughter in 6 of 6 hits while she was there and no one in the one after her
    /// removal). A zone summon casts in its own (ours: no capture shows a Spikebot's touch).
    fn cast_by(&self, holder: EntityId, applies: &Applies) -> EntityId {
        if !applies.by_holder {
            return NO_CASTER;
        }
        let ranked = self.ents.brain.get(&holder).filter(|mind| mind.ranked);
        if let Some(owner) = ranked.and_then(|mind| mind.view.owner) {
            let there = self.ents.brain.contains_key(&owner);
            return if there { owner } else { NO_CASTER };
        }
        self.ents.owner.get(&holder).copied().unwrap_or(holder)
    }

    /// Holds the damage copy `id` of `base` that a mob's fire added at `now` [`COPY_HOLD`] past
    /// its life, its 0x142 still first (module docs).
    fn hold_copy(&mut self, id: EntityId, base: &EffectBase, now: Instant) {
        let Some(copy) = self.effects.get_mut(id) else {
            return;
        };
        let on_player = self.ents.session.contains_key(&copy.holder);
        let held = end_of(base, on_player, now).and_then(|end| end.checked_add(COPY_HOLD));
        copy.end = held.into_iter().chain(copy.removal).min();
    }

    /// Who an absorb that `ask` applies fills (module docs): with `to_parent` the holder of the
    /// first effect up the chain of parents, else its caster; else its holder's owner.
    fn absorber(&self, ask: Ask, to_parent: bool) -> EntityId {
        if !to_parent {
            return self
                .ents
                .owner
                .get(&ask.holder)
                .copied()
                .unwrap_or(ask.holder);
        }
        let mut first = ask.parent.and_then(|id| self.effects.get(id));
        for _ in 0..MAX_DEPTH {
            match first.and_then(|effect| self.effects.get(effect.parent?)) {
                Some(up) => first = Some(up),
                None => break,
            }
        }
        first.map_or(ask.caster, |effect| effect.holder)
    }

    /// Whether `entity` keeps fuel pools ([`FUEL_POOLS_COMPONENT`]): a player, or an entity whose
    /// prefab holds them.
    pub(crate) fn holds_pools(&self, entity: EntityId) -> bool {
        self.ents.session.contains_key(&entity)
            || self
                .prefab_of(entity)
                .is_some_and(|prefab| prefab.has(FUEL_POOLS_COMPONENT))
    }

    /// A 0x220's removal of `holder` `seconds` after `now` (module docs): only an ability entity's,
    /// only when they are 0 or more, in place of the end it had, unless that is [`ALREADY_DUE`].
    fn set_removal(&mut self, holder: EntityId, seconds: f64, now: Instant) {
        let due = (self.ents.end(holder))
            .is_some_and(|end| end.saturating_duration_since(now) <= ALREADY_DUE);
        if !self.ents.owner.contains_key(&holder) || due {
            return;
        }
        let at = (seconds.is_finite() && seconds >= 0.0)
            .then(|| Duration::try_from_secs_f64(seconds).ok())
            .flatten()
            .and_then(|lasts| now.checked_add(lasts));
        self.ents.removal.extend(at.map(|at| (holder, at)));
    }

    /// The holder's intercepts on the effect at `key` (module docs): whether one blocked it.
    fn intercept(
        &mut self,
        ask: Ask,
        key: &str,
        via: Via,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) -> bool {
        let content = &self.content;
        let catching: Vec<(EntityId, bool, String, bool)> =
            self.effects
                .on(ask.holder)
                .filter_map(|held| {
                    let EffectDetail::Intercept(intercept) =
                        &content.prefabs.get(&held.prefab)?.effect.as_ref()?.detail
                    else {
                        return None;
                    };
                    if !INTERCEPTING_MODES.contains(&intercept.mode)
                        || (intercept.own_caster && held.caster != ask.caster)
                    {
                        return None;
                    }
                    let entry = intercept.entries.iter().find(|entry| {
                        entry.intercepts.iter().any(|path| prefab_key(path) == key)
                    })?;
                    Some((
                        held.id,
                        intercept.mode == BLOCKING_MODE,
                        entry.into.clone(),
                        intercept.removes,
                    ))
                })
                .collect();
        for (by, blocked, into, removes) in catching {
            if self.effects.get(by).is_none() {
                continue;
            }
            let into = (!into.is_empty()).then_some(into);
            trace!(holder = %ask.holder, prefab = %key, intercept = %by, blocked, "an effect intercepted");
            out.steps.push(Step {
                prefab: key.to_owned(),
                depth,
                outcome: Outcome::Intercepted {
                    by,
                    into: into.clone(),
                    blocked,
                },
            });
            if removes {
                self.end_effect(by, true, &mut out.events);
            }
            if let Some(into) = into {
                self.apply_step(ask, &into, via, now, depth + 1, out);
            }
            if blocked {
                return true;
            }
        }
        false
    }

    /// Refreshes `holder`'s held effects whose prefab is one of `paths` at `now`, a renew's (module
    /// docs): what that tells.
    fn renew(&mut self, holder: EntityId, paths: &[String], now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let held: Vec<(EntityId, String)> = (self.effects.on(holder))
            .filter(|effect| paths.contains(&effect.prefab))
            .map(|effect| (effect.id, effect.prefab.clone()))
            .collect();
        let mut events = Vec::new();
        for (id, prefab) in held {
            let base = content.prefabs.get(&prefab).and_then(|p| p.effect.as_ref());
            if let Some(effect) = base {
                self.refresh_effect(id, None, &effect.base, now, &mut events);
            }
        }
        events
    }

    /// Refreshes the held effect `id` at `now` with `source` (module docs).
    fn refresh_effect(
        &mut self,
        id: EntityId,
        source: Option<i64>,
        base: &EffectBase,
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) {
        let Some(effect) = self.effects.get_mut(id) else {
            return;
        };
        effect.start = now;
        effect.refreshes = effect.refreshes.saturating_add(1);
        effect.state.leeched = false;
        if effect.state.shield_hits.is_some() {
            effect.state.shield_hits = Some(0);
        }
        if effect.state.absorbed.is_some() {
            effect.state.absorbed = Some(0.0);
        }
        let on_player = self.ents.session.contains_key(&effect.holder);
        let (was_end, was_source) = (effect.end, effect.source);
        effect.end = end_of(base, on_player, now)
            .into_iter()
            .chain(effect.removal)
            .min();
        // Patched only where its add carried one.
        let patched = effect.source.and(source);
        if patched.is_some() {
            effect.source = patched;
        }
        let damage = self.content.prefabs.get(&effect.prefab).and_then(dot::of);
        let grows = damage.filter(|_| effect.state.own_rules);
        let grown = grows.map_or_else(Vec::new, |damage| dot::grow(damage, &mut effect.state));
        debug!(holder = %effect.holder, effect = %id, prefab = %effect.prefab, "effect refreshed");
        // One that never ends, refreshed with no new source or growth, is told as it was (ours).
        let unchanged = was_end.is_none()
            && effect.end.is_none()
            && effect.source == was_source
            && grown.is_empty();
        let event = WorldEvent::EffectRefreshed {
            holder: effect.holder,
            effect: id,
            map: effect.map,
            component: effect.component,
            index: effect.component / 2,
            source: patched,
            start: now,
            grown,
            patch: !effect.rpc_refresh,
        };
        if effect.rpc_refresh {
            let to = self.ents.session.get(&effect.holder);
            events.extend(to.map(|&to| Outgoing::new(to, event)));
            return;
        }
        if !effect.told || unchanged {
            return;
        }
        events.extend(self.to_all(&event));
    }

    /// Adds the effect `found` (at `key`) to the holder `ask` names (module docs): its id.
    fn add_effect(
        &mut self,
        ask: Ask,
        key: &str,
        found: &Prefab,
        via: Via,
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) -> EntityId {
        let id = self.ids.next();
        let Some(component) = &found.effect else {
            return id;
        };
        let transient = via == Via::Applier && !has_tag(&found.tags, TRANSIENT);
        let mut tags = found.tags.clone();
        if transient {
            tags.push(TRANSIENT.to_owned());
        }
        let on_player = self.ents.session.contains_key(&ask.holder);
        let removal = life_end(found, now);
        let lasts = end_of(&component.base, on_player, now);
        // A held 0x5C's or a fuel tier's stats child on a player tells its mods alone, and a drain
        // nothing (module docs).
        let parent = ask.parent.and_then(|parent| self.effects.get(parent));
        let parent = parent.and_then(|parent| self.content.prefabs.get(&parent.prefab));
        let in_held = parent.and_then(|parent| Some(&parent.effect.as_ref()?.detail));
        let in_held = in_held.is_some_and(|detail| {
            detail.held_list().is_some() || matches!(detail, EffectDetail::FuelTiers(_))
        });
        let mods_alone = on_player && in_held && component.component == STAT_EFFECT_COMPONENT;
        let particle = component.component == BARE_EFFECT_COMPONENT && found.has(VFX_MODULE);
        let shown = shows(found) || particle;
        // A grapple's attach is told (OBSERVED 4 of 4; crate::ability_entities's `grapple`).
        let told = via != Via::System
            && (!found.is_inline() || component.component == GRAPPLE_ATTACH_COMPONENT)
            && ![DRAIN_COMPONENT, INTERCEPT_COMPONENT].contains(&component.component)
            && (shown || !mods_alone)
            && (!SERVER_ONLY.contains(&component.component)
                || shown
                || (component.detail.held_list()).is_some_and(|list| !list.icon.is_empty()));
        let effect = Effect {
            id,
            prefab: key.to_owned(),
            component: component.component,
            holder: ask.holder,
            caster: ask.caster,
            source: ask.source,
            map: via.map(),
            transient,
            tags,
            parent: ask.parent,
            told,
            rpc_refresh: via == Via::System && on_player,
            start: now,
            end: lasts.into_iter().chain(removal).min(),
            removal,
            refreshes: 0,
            state: KindState::starting(found, now),
        };
        debug!(holder = %ask.holder, effect = %id, prefab = %key, "effect added");
        if told {
            let event = WorldEvent::EffectAdded {
                holder: ask.holder,
                effect: id,
                map: effect.map,
                prefab: effect.prefab.clone(),
                component: effect.component,
                source: effect.source,
                caster: ask.caster,
                team: self.ents.team(ask.caster),
                start: now,
                transient,
                next_tick: effect.state.next_tick,
                // An ability entity holds effects from its birth alone (crate::ability_entities),
                // whose f2 is the holder; any other's is the caster.
                from: if self.ents.owner.contains_key(&ask.holder) {
                    ask.holder
                } else {
                    ask.caster
                },
            };
            events.extend(self.to_all(&event));
        }
        self.effects.insert(id, effect);
        if let Some(stats) = stat_effect(found) {
            let source = mods_source(stats, ask.holder, id);
            self.put_mods(id, ask.holder, source, &stats.modifiers, true, events);
        }
        if let Some(EffectDetail::Transmute(rule)) = found.effect.as_ref().map(|e| &e.detail)
            && let Some(&session) = self.ents.session.get(&ask.holder)
            && let Some(player) = self.players.get_mut(&session)
        {
            player.stats.transmute(id.0, Some(rule));
            self.follow_max_health(session);
        }
        // A stun's, a damage over time's start.
        self.kind_started(id, now, events);
        let player_chain = self.player_of(root_of(&self.ents, ask.caster)).is_some();
        if player_chain || self.ents.brain.contains_key(&ask.caster) {
            self.run_own_rules(id, events);
        }
        id
    }

    /// Has the damage over time `id` run its s1.f8 mods and s1.f11 growth (module docs).
    pub(crate) fn run_own_rules(&mut self, id: EntityId, events: &mut Vec<Outgoing>) {
        let content = Arc::clone(&self.content);
        let Some(effect) = self.effects.get_mut(id) else {
            return;
        };
        let Some(damage) = content.prefabs.get(&effect.prefab).and_then(dot::of) else {
            return;
        };
        effect.state.own_rules = true;
        let holder = effect.holder;
        self.put_mods(id, holder, id, &damage.modifiers, true, events);
    }

    /// Puts the mods `modifiers` of the effect `id`, their source `source`, on `holder`: a
    /// player's sheet, a mob's or a minion's, a minion's health told where its most moved it;
    /// another ability entity keeps none here (module docs). No `modifiers` clears them; the
    /// change is told when `told`.
    pub(crate) fn put_mods(
        &mut self,
        id: EntityId,
        holder: EntityId,
        source: EntityId,
        modifiers: &[Modifier],
        told: bool,
        events: &mut Vec<Outgoing>,
    ) {
        if let Some(&session) = self.ents.session.get(&holder) {
            let Some(player) = self.players.get_mut(&session) else {
                return;
            };
            let change = player.stats.set(Source::Effect(id.0), modifiers.to_vec());
            let entity = player.entity;
            self.follow_max_health(session);
            if told && !change.is_empty() {
                let event = WorldEvent::EffectStatsChanged {
                    player: entity,
                    effect: id,
                    source,
                    change,
                };
                events.extend(self.to_all(&event));
            }
        } else {
            let entries = modifiers
                .iter()
                .map(|modifier| MobModifier {
                    modifier: modifier.clone(),
                    // The id's eight bytes as they are.
                    source: source.0 as i64,
                })
                .collect();
            let before = self.ents.vitals.get(&holder).map(Vitals::now);
            if let Some(change) = self.set_mob_mods(holder, id, entries)
                && told
                && !change.is_empty()
            {
                let event = WorldEvent::MobSheetChanged {
                    mob: holder,
                    change,
                };
                // A minion's to those told of it, as its other updates.
                events.extend(self.to_viewers(holder, &event));
            }
            self.tell_minion_health(holder, before, events);
        }
    }

    /// Tells `holder`'s health to the players told of it, where it is a minion whose mods moved
    /// it from `before`.
    fn tell_minion_health(
        &self,
        holder: EntityId,
        before: Option<f64>,
        events: &mut Vec<Outgoing>,
    ) {
        let health = self.ents.vitals.get(&holder).map(Vitals::now);
        if let Some(health) = health.filter(|_| health != before)
            && self.ents.minion.contains_key(&holder)
        {
            let event = WorldEvent::MobHealth {
                mob: holder,
                health,
            };
            events.extend(self.to_viewers(holder, &event));
        }
    }

    /// Ends the effect `id`: its removal and its mods' when `told`, else silently, then its held
    /// parent if the parent's s1.f7 lists it (module docs).
    fn end_effect(&mut self, id: EntityId, told: bool, events: &mut Vec<Outgoing>) {
        // A parent that is ending is gone from the store already, so its own s1.f3 does not end it
        // again (FACT `FUN_140792900` for f7; the guard ours).
        let listed = |parent: &Effect, child: &Effect| {
            let found = self.content.prefabs.get(&parent.prefab);
            let detail = found.and_then(|found| Some(&found.effect.as_ref()?.detail));
            matches!(detail, Some(EffectDetail::Apply(list)) if list.field_7.contains(&child.prefab))
        };
        let parent = (self.effects.get(id)).and_then(|child| {
            let parent = self.effects.get(child.parent?)?;
            listed(parent, child).then_some(parent.id)
        });
        self.end_one(id, told, events);
        if let Some(parent) = parent {
            self.end_effect(parent, told, events);
        }
    }

    /// Whether an effect of `prefab` takes its children along at its end: a held 0x5C's when its
    /// s1.f3 says so (FACT `FUN_140792900`), a pulse's with its s1.f11 (FACT `FUN_1405fcd40`) or
    /// when they are auras (`aura`), a trigger's with its f20, a consume listener's with its s1.f11
    /// (INFERRED, `listener`), a ride trigger's always (`trigger`)
    /// and a cooldown watcher's always (FACT `FUN_14065db90`).
    fn takes_along(&self, prefab: &str) -> bool {
        let found = self.content.prefabs.get(prefab);
        match found.and_then(|found| Some(&found.effect.as_ref()?.detail)) {
            Some(EffectDetail::Apply(list) | EffectDetail::Aura(Aura { list, .. })) => {
                list.ends_children
            }
            Some(EffectDetail::Pulse(pulse)) => {
                pulse.applies.removed_at_end || self.spreads_aura(&pulse.applies)
            }
            Some(EffectDetail::Trigger(trigger)) => trigger.removes_at_end,
            Some(EffectDetail::UseTrigger(listener)) => listener.applies.removed_at_end,
            Some(EffectDetail::RideTrigger { .. } | EffectDetail::CooldownWatch { .. }) => true,
            _ => false,
        }
    }

    /// [`Sim::end_effect`] of `id` alone, with its children.
    fn end_one(&mut self, id: EntityId, told: bool, events: &mut Vec<Outgoing>) {
        let Some(effect) = self.effects.remove(id) else {
            return;
        };
        debug!(holder = %effect.holder, effect = %id, prefab = %effect.prefab, told, "effect ended");
        if told && effect.told {
            let event = WorldEvent::EffectRemoved {
                holder: effect.holder,
                effect: id,
                map: effect.map,
            };
            events.extend(self.to_all(&event));
        }
        if !self.effects.bulk {
            self.catch_removal(&effect, events);
        }
        if self.takes_along(&effect.prefab) {
            // One on another holder is told its end, whatever the parent's, while that holder is
            // live or a player, dead or not: a dead player's own ends are told (`tick_effects`),
            // and one ended silently would keep its icon and stats on the client through the
            // respawn (critic W4: a parent whose holder goes in its owner's death tick).
            let shown =
                |holder: EntityId| self.live(holder) || self.ents.session.contains_key(&holder);
            let children: Vec<(EntityId, bool)> = self
                .effects
                .iter()
                .filter(|child| child.parent == Some(id))
                .map(|child| {
                    let elsewhere = child.holder != effect.holder && shown(child.holder);
                    (child.id, told || elsewhere)
                })
                .collect();
            for (child, tell) in children {
                self.end_effect(child, tell, events);
            }
        }
        // A stun's, a damage over time's end.
        self.kind_ended(&effect, told, events);
        let holder = effect.holder;
        if let Some(&session) = self.ents.session.get(&holder)
            && let Some(player) = self.players.get_mut(&session)
        {
            player.stats.transmute(id.0, None);
        }
        let stats = self
            .content
            .prefabs
            .get(&effect.prefab)
            .and_then(stat_effect);
        let source = stats.map_or(id, |stats| mods_source(stats, holder, id));
        self.put_mods(id, holder, source, &[], told, events);
    }

    /// Ends each of `ids` still held, told or not.
    pub(crate) fn end_effects(&mut self, ids: Vec<EntityId>, told: bool) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for id in ids {
            self.end_effect(id, told, &mut events);
        }
        events
    }

    /// [`Sim::end_effects`] as a bulk end, which fires no mode 2 (module docs).
    pub(crate) fn end_bulk(&mut self, ids: Vec<EntityId>, told: bool) -> Vec<Outgoing> {
        let was = self.effects.set_bulk(true);
        let events = self.end_effects(ids, told);
        self.effects.set_bulk(was);
        events
    }

    /// The mode-2 intercepts `gone`'s holder holds that catch it at its removal (module docs; FACT
    /// `FUN_1406e6d30`, `FUN_1406e6670`): every entry listing its path queues its replacement,
    /// as modes 0, 1 and 5 take theirs, and with f3 the intercept goes. Each replacement's world
    /// check then keeps the one for the world (FACT, 103-475: `solar_wings_intercept` lists
    /// `solar_wings_end_effect`, PvE 4 s, then its PvP twin, 1.5 s, for the same path).
    fn catch_removal(&mut self, gone: &Effect, events: &mut Vec<Outgoing>) {
        let content = Arc::clone(&self.content);
        let (mut caught, mut spent) = (Vec::new(), Vec::new());
        let intercepts = self.effects.on(gone.holder);
        for held in intercepts.filter(|held| held.component == INTERCEPT_COMPONENT) {
            let found = content.prefabs.get(&held.prefab);
            let Some(EffectDetail::Intercept(intercept)) =
                found.and_then(|found| Some(&found.effect.as_ref()?.detail))
            else {
                continue;
            };
            if intercept.mode != REMOVAL_MODE
                || (intercept.own_caster && held.caster != gone.caster)
            {
                continue;
            }
            let lists = |entry: &&InterceptEntry| {
                (entry.intercepts.iter()).any(|path| prefab_key(path) == gone.prefab)
            };
            let entries: Vec<&InterceptEntry> = intercept.entries.iter().filter(lists).collect();
            if entries.is_empty() {
                continue;
            }
            let (caster, source) = if intercept.cast {
                (held.caster, held.source.filter(|_| intercept.sourced))
            } else {
                (NO_CASTER, None)
            };
            let (holder, refresh, parent) = (gone.holder, Refresh::Caster, None);
            let ask = Ask {
                holder,
                caster,
                source,
                refresh,
                parent,
            };
            for entry in entries.into_iter().filter(|entry| !entry.into.is_empty()) {
                caught.push((ask, entry.into.clone()));
            }
            if intercept.removes {
                spent.push(held.id);
            }
        }
        self.effects.caught.extend(caught);
        for id in spent {
            self.end_effect(id, true, events);
        }
    }

    /// Applies at `now` the replacements the mode-2 intercepts queued, each as a hit's effect, a
    /// held copy from the same caster refreshed (FACT `FUN_1406c26c0`), until none is left.
    fn run_caught(&mut self, now: Instant, depth: u8, out: &mut Application) {
        while !self.effects.caught.is_empty() {
            for (ask, into) in std::mem::take(&mut self.effects.caught) {
                self.apply_step(ask, &into, Via::Hit, now, depth, out);
            }
            if out.steps.len() >= MAX_STEPS {
                self.effects.caught.clear();
            }
        }
    }
}

/// Whether `effect` fires at `now` before its end (`periodic`): a 0x5C whose list is due, or a
/// one-period 0x13C ([`lives_one_period`]) whose one fire fell due by its end.
fn fires_first(prefabs: &Prefabs, effect: &Effect, now: Instant) -> bool {
    let Some(at) = effect.state.next_fire.filter(|at| *at <= now) else {
        return false;
    };
    if effect.component == APPLY_EFFECTS_COMPONENT {
        return true;
    }
    let found = prefabs
        .get(&effect.prefab)
        .and_then(|prefab| prefab.effect.as_ref());
    found.is_some_and(lives_one_period) && effect.end.is_some_and(|end| at <= end)
}

/// Whether `found` is a 0x13C that lives exactly one period and does not fire at once, so fires
/// once at its end (`fires_first`). INFERRED from their data: each of the twelve such install
/// timers, the Sun Snare mine's trigger among them, arms a trigger or spawn that a single fire
/// completes.
pub(crate) fn lives_one_period(found: &libretrv_content::tables::Effect) -> bool {
    let once = |timer: &Periodic| !timer.at_once && found.base.duration == timer.period;
    matches!(&found.detail, EffectDetail::Periodic(timer) if once(timer))
}

/// `stats` without any effect's mods ([`crate::stats::Source::Effect`]), and `vitals` within the
/// maximum they then give when they held any: a player takes its stats and health to its next
/// world without the effects it left behind (module docs), and on foot, as its client arrives
/// ([`StatSheet::ride`]).
pub(crate) fn without_effects(mut stats: StatSheet, mut vitals: Vitals) -> (StatSheet, Vitals) {
    stats.ride(Vec::new());
    if stats.clear_effects() {
        vitals.follow(stats.max_health());
    }
    (stats, vitals)
}

impl Instance {
    /// The effects the instance holds.
    #[must_use]
    pub fn effects(&self) -> &EffectStore {
        &self.sim.effects
    }

    /// The modifier sheet of the mob `mob` ([`crate::mobs::sheet`]); `None` for one the instance
    /// does not keep.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn mob_sheet(&self, mob: EntityId) -> Option<&crate::mobs::sheet::MobSheet> {
        self.sim.ents.brain.get(&mob).map(|mind| &mind.sheet)
    }

    /// `session`'s player asks to end its effect `id` (`UserRequestRemoveEffect`, FACT
    /// `FUN_1406bd780`): one whose prefab a player may remove ([`Prefab::removable`]) ends as any
    /// end, told, its children and its parent's f7 with it; any other id changes nothing.
    pub(crate) fn click_off(&mut self, session: SessionId, id: EntityId) -> Vec<Outgoing> {
        let holder = self.player_state(session).map(|player| player.entity);
        let held = self
            .sim
            .effects
            .get(id)
            .filter(|effect| Some(effect.holder) == holder);
        let prefabs = &self.sim.content.prefabs;
        if !held.is_some_and(|effect| prefabs.get(&effect.prefab).is_some_and(Prefab::removable)) {
            debug!(session = %session, effect = %id, "a click-off of no removable effect ignored");
            return Vec::new();
        }
        self.sim.end_effects(vec![id], true)
    }
}

impl Sim {
    /// The effects' part of the tick at `now` (module docs): the cooldown watchers hear first
    /// (`kinds`), the scales by health added before it take their first check (`scale`), the
    /// gone holders' effects drop, then each effect past its end ends with its removal in id
    /// order, those that fire first (`fires_first`) firing first.
    pub(crate) fn tick_effects(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut events = self.hear_cooldowns(now);
        events.extend(self.alight_late(now));
        events.extend(self.grow_started(now));
        if self.effects.is_empty() && self.effects.caught.is_empty() {
            return events;
        }
        let mut silent = Vec::new();
        let mut told = Vec::new();
        let mut due = Vec::new();
        let prefabs = &self.content.prefabs;
        for effect in self.effects.iter() {
            let (id, holder) = (effect.id, effect.holder);
            let dead = self.ents.dead(holder);
            if !self.ents.holder.contains_key(&holder) {
                silent.push(id);
            } else if dead && self.ents.session.contains_key(&holder) {
                told.push(id);
            } else if dead {
                silent.push(id);
            } else if effect.state.given_back
                || effect.state.despawning
                || self.pull_lost(effect)
                || effect.end.is_some_and(|end| now > end)
                    && !fires_first(prefabs, effect, now)
                    && !self.holds_form(effect)
            {
                due.push(id);
            }
        }
        events.extend(self.end_bulk(silent, false));
        events.extend(self.end_bulk(told, true));
        // A damage over time that expires gives the ticks it still owes before its end
        // hit.
        self.owe_ticks(&due, now);
        events.extend(self.end_effects(due, true));
        // What these ends' mode 2 and the others' since the last tick queued.
        let mut caught = Application::default();
        self.run_caught(now, 0, &mut caught);
        self.effects.spawns.extend(caught.spawns);
        events.extend(caught.events);
        events
    }

    /// Drops the effects `holder` holds, telling nothing but the ends of their children on other
    /// holders: its leave, its world change, its logout, its going.
    pub(crate) fn drop_effects_of(&mut self, holder: EntityId) -> Vec<Outgoing> {
        let held: Vec<EntityId> = self.effects.on(holder).map(|effect| effect.id).collect();
        self.end_bulk(held, false)
    }

    /// Ends, with their removals, the effects `holder` holds that come from one of `items`
    /// ([`from_item`]): a class switch's, for the items of the bar it leaves (module docs;
    /// `Instance::leave_class` calls it).
    pub(crate) fn end_item_effects(&mut self, holder: EntityId, items: &[i64]) -> Vec<Outgoing> {
        let held: Vec<EntityId> = self
            .effects
            .on(holder)
            .filter(|effect| items.iter().any(|&item| from_item(effect, item)))
            .map(|effect| effect.id)
            .collect();
        self.end_bulk(held, true)
    }

    /// Ends, with their removals, the effects `holder` holds that come from `item`
    /// ([`from_item`]): a toggle's off press's, as any removal (FACT `FUN_140742470`).
    pub(crate) fn end_toggle(&mut self, holder: EntityId, item: i64) -> Vec<Outgoing> {
        let on = self.effects.on(holder);
        let held = on
            .filter(|effect| from_item(effect, item))
            .map(|effect| effect.id);
        let held = held.collect();
        self.end_effects(held, true)
    }

    /// Ends, with their removals, the effects the player `holder` holds whose prefab's 0x210
    /// names a class other than its own (module docs): a class switch's, after its old bar's.
    pub(crate) fn end_other_class(&mut self, holder: EntityId) -> Vec<Outgoing> {
        let Some(own) = self.class_number(holder) else {
            return Vec::new();
        };
        let prefabs = &self.content.prefabs;
        let class = |effect: &Effect| prefabs.get(&effect.prefab)?.owner_check?.class;
        let held =
            (self.effects.on(holder)).filter(|effect| class(effect).is_some_and(|c| c != own));
        let held = held.map(|effect| effect.id).collect();
        self.end_bulk(held, true)
    }

    /// `session`'s player's quick-slot mode is now `mode` ([`crate::AbilityInput::Mode`]): each
    /// effect it holds whose own 0x1DE asks for a mode, but those its worn items put on, is asked
    /// again at `now`, and one that fails ends, told, with its children (ours).
    pub(crate) fn set_mode(
        &mut self,
        session: SessionId,
        mode: i64,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(player) = self.players.get_mut(&session) else {
            return Vec::new();
        };
        player.mode = mode;
        let holder = player.entity;
        let worn: Vec<EntityId> = (player.worn.iter())
            .flat_map(|on| on.effects.clone())
            .collect();
        let content = Arc::clone(&self.content);
        let asks_mode = |gate: &Requirements| {
            (gate.conditions.iter()).any(|c| matches!(c, Condition::QuickSlotMode(_)))
        };
        let failed = (self.effects.on(holder))
            .filter(|held| !worn.contains(&held.id))
            .filter(|held| {
                let found = content.prefabs.get(&held.prefab);
                let gate = found.and_then(|found| found.requirements.as_ref());
                gate.is_some_and(|gate| asks_mode(gate) && !self.meets_all(holder, gate, now))
            })
            .map(|held| held.id)
            .collect();
        self.end_effects(failed, true)
    }
}

// The stun's check of a begin, which effects come from an ability item, an item's own cast, and
// what a player who comes later is shown of the effects held (`show`).

impl EffectStore {
    /// Whether `holder` holds a stun, an effect whose kind is 0x1E4 (module docs): a stunned
    /// player's begins are refused while it holds it, and its running ability is left alone (FACT,
    /// the note's section 4.1: the stun ORs 4 into the combat input's +0xf4, which `FUN_1407641a0`
    /// and `FUN_140763d50` check before a begin; [`crate::abilities`]). It holds the stun until the
    /// tick that ends it, as [`KindState::stunned`] says.
    pub(crate) fn holds_stun(&self, holder: EntityId) -> bool {
        self.on(holder).any(|effect| effect.state.stunned)
    }
}

/// Whether `effect` comes from the ability item `item` (the id's eight bytes as they are), as a
/// 0x10E's self path ties it (FACT `FUN_1407428b0`, the note's section 4.3): its source is the
/// item, as with f20 true, or the item is its caster with the source 0
/// ([`crate::abilities::ITEM_CAST_SOURCE`]), as with f20 false. A class switch ends these for
/// the items of the bar it leaves (module docs; ours).
pub(crate) fn from_item(effect: &Effect, item: i64) -> bool {
    effect.source == Some(item)
        || (effect.source == Some(crate::abilities::ITEM_CAST_SOURCE)
            && effect.caster.0 as i64 == item)
}

impl Sim {
    /// Applies `prefab` to `holder` as a 0x10E's self path with f20 false puts it on its caster:
    /// cast by the ability item `item` with the source 0 ([`crate::abilities::ITEM_CAST_SOURCE`]),
    /// as an applier, at `now`, as [`Sim::apply`] does, except that a held copy of the prefab with
    /// the source 0 is refreshed whatever item cast it (module docs): one copy per prefab, however
    /// many item ids a client sends.
    pub(crate) fn apply_item_cast(
        &mut self,
        holder: EntityId,
        item: EntityId,
        prefab: &str,
        now: Instant,
    ) -> Application {
        let ask = Ask {
            holder,
            caster: item,
            source: Some(crate::abilities::ITEM_CAST_SOURCE),
            refresh: Refresh::Source,
            parent: None,
        };
        self.apply_asked(ask, prefab, Via::Applier, now)
    }

    /// Puts the server's own effects `paths` on the player `holder` at `now`, a jump's or a placed
    /// block's (tuning.yaml's `player`): each as [`Sim::apply`] does, the holder its own caster
    /// (ours: the exe passes none), through [`Via::System`]. What they tell, and the spawns they
    /// ask for.
    pub(crate) fn apply_system(
        &mut self,
        holder: EntityId,
        paths: &[String],
        now: Instant,
    ) -> Landed {
        let mut landed = Landed::default();
        for path in paths {
            let applied = self.apply((holder, holder, None), path, Via::System, now);
            landed.events.extend(applied.events);
            landed.spawns.extend(applied.spawns);
        }
        landed
    }

    /// Applies `prefab` to `holder` as the 0x12A of its worn item `item` puts it on (FACT
    /// `FUN_1406cf620`): as an applier at `now`, as [`Sim::apply`] does, except that no held copy
    /// is refreshed. With f1 false, `casts`, it has no caster ([`NO_CASTER`]) and no source; with
    /// f1 true the wearer casts it with the item as its source (ours; the exe's source is UNKNOWN).
    pub(crate) fn apply_worn(
        &mut self,
        holder: EntityId,
        item: u64,
        casts: bool,
        prefab: &str,
        now: Instant,
    ) -> Application {
        // The id's eight bytes as they are.
        let (caster, source) = if casts {
            (holder, Some(item as i64))
        } else {
            (NO_CASTER, None)
        };
        let ask = Ask {
            holder,
            caster,
            source,
            refresh: Refresh::Never,
            parent: None,
        };
        self.apply_asked(ask, prefab, Via::Applier, now)
    }

    /// Applies `prefab` to `holder` as its class prefab's f30 puts it on (INFERRED
    /// `FUN_1406449d0`): as [`Sim::apply_worn`] does, cast by the holder with the source 0
    /// (OBSERVED: the Fae Trickster's switch frames tell s0 {f0 the player, f1 0}).
    pub(crate) fn apply_class_worn(
        &mut self,
        holder: EntityId,
        prefab: &str,
        now: Instant,
    ) -> Application {
        let ask = Ask {
            holder,
            caster: holder,
            source: Some(crate::abilities::ITEM_CAST_SOURCE),
            refresh: Refresh::Never,
            parent: None,
        };
        self.apply_asked(ask, prefab, Via::Applier, now)
    }

    /// Applies `prefab` to `holder` as a 0x158's pulse puts it on
    /// ([`libretrv_content::tables::AreaEffect`]): as a hit's f16 at `now`, by `caster` as
    /// [`Sim::apply`] does, or with `None` by no one, refreshing no held copy (FACT `FUN_1406c2010`
    /// skips the refresh, `FUN_1406c0560`).
    pub(crate) fn apply_area(
        &mut self,
        holder: EntityId,
        caster: Option<EntityId>,
        prefab: &str,
        now: Instant,
    ) -> Application {
        let ask = Ask {
            holder,
            caster: caster.unwrap_or(NO_CASTER),
            source: None,
            refresh: caster.map_or(Refresh::Never, |_| Refresh::Caster),
            parent: None,
        };
        self.apply_asked(ask, prefab, Via::Hit, now)
    }

    /// The mob `id`'s own effects at its birth, before its spawn is told:
    /// what its prefab's 0x140 applies, as an ability entity's does (FACT
    /// `FUN_1406be050`), cast by itself, each that the engine runs whole
    /// ([`Readiness::chain_ready`]) on it, once, its health keeping its share of the most they
    /// leave it (ours). Their adds are told to no one, and their mods and that most
    /// go in its spawn ([`MobView::mods`], [`MobView::health`]; OBSERVED 103-463 capture:
    /// the Dreadnought's MaxHealth × 3, 3 of 3, and the snakes' × 0.5, 17 of 17, in the
    /// spawn's 0x0E f1 with the whole health in 0x02 and no 0x102 entry). What the players are
    /// told after its spawn of the rest they did, and the spawns they asked for.
    ///
    /// [`MobView::mods`]: crate::MobView::mods
    /// [`MobView::health`]: crate::MobView::health
    pub(crate) fn own_born(&mut self, id: EntityId, now: Instant) -> Application {
        let content = Arc::clone(&self.content);
        let own = (self.ents.spawned.get(&id)).and_then(|own| content.prefabs.get(&own.prefab));
        // A mob whose world's owner runs its own effects (a cave's blastflower's death trigger,
        // crate::geode::flowers): nothing applied.
        let held = &self.effects.held_births;
        if own.is_some_and(|own| held.iter().any(|path| path.eq_ignore_ascii_case(&own.path))) {
            return Application::default();
        }
        let ranked = self.ents.brain.get(&id).is_some_and(|mind| mind.ranked);
        let at_spawn = own.and_then(|own| own.at_spawn.as_ref());
        let paths = at_spawn.map(|at_spawn| spawn_effects(at_spawn, ranked));
        let before = self.ents.vitals.get(&id).copied();
        let mut out = Application::default();
        for path in paths.unwrap_or_default() {
            if !Readiness::of_chain(path, &content.prefabs).chain_ready() {
                debug!(effect = %path, "a mob's own effect the engine does not run whole");
                continue;
            }
            let applied = self.apply_untold(id, path, now);
            // Its sheet's change goes in its spawn instead.
            let in_spawn = |event: &WorldEvent| matches!(event, WorldEvent::MobSheetChanged { mob, .. } if *mob == id);
            let told = applied
                .events
                .into_iter()
                .filter(|out| !in_spawn(&out.event));
            out.events.extend(told);
            out.spawns.extend(applied.spawns);
        }
        let ents = &mut self.ents;
        let (Some(mind), Some(vitals), Some(before)) =
            (ents.brain.get_mut(&id), ents.vitals.get_mut(&id), before)
        else {
            return out;
        };
        if vitals.max != before.max {
            let share = before.now() / before.max;
            *vitals = Vitals::born(vitals.max * share, vitals.max).unwrap_or(*vitals);
        }
        mind.view.health = vitals.max;
        let mods = mind.sheet.entries().range(FIRST_EFFECT_KEY..);
        mind.view.mods = mods.map(|(key, entry)| (*key, entry.clone())).collect();
        out
    }

    /// Applies `path` to the mob `id`, cast by itself, as [`Sim::apply`] does, its adds on `id`
    /// told to no one ([`Sim::own_born`], a 0x10E's f2; OBSERVED 103-463 capture, 0 of
    /// 2; INFERRED for every mob's 0x10E).
    pub(crate) fn apply_untold(&mut self, id: EntityId, path: &str, now: Instant) -> Application {
        let mut applied = self.apply((id, id, None), path, Via::Applier, now);
        let added = applied.steps.iter().filter_map(|step| match step.outcome {
            Outcome::Added(effect) => Some(effect),
            _ => None,
        });
        let added: Vec<EntityId> = added.collect();
        for &effect in &added {
            if let Some(held) = self.effects.get_mut(effect).filter(|e| e.holder == id) {
                held.told = false;
            }
        }
        applied.events.retain(|out| {
            !matches!(&out.event, WorldEvent::EffectAdded { holder, effect, .. }
                if *holder == id && added.contains(effect))
        });
        applied
    }

    /// The `attached` of the mob `id`'s zone spawn's f14 at its birth, after its spawn,
    /// each cast by their `caster` (INFERRED) that the engine runs whole
    /// as a mob's on it, once, its health keeping its share of the most they leave it (ours):
    /// what the players are told, their adds and mods in its birth's frame, and its health where
    /// it is not its spawn's. Health those effects changed goes with its first transform update, a
    /// transform period on ([`Sim::born_health`]; OBSERVED 103-463 capture: the eyes'
    /// MaxHealth × 0.2 told in 0x02 about 1.01 s on, 11 of 11).
    pub(crate) fn mob_born(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        (attached, caster): (&[String], EntityId),
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let before = self.ents.vitals.get(&id).copied();
        let mut events = Vec::new();
        for path in attached {
            if !Readiness::of_chain(path, &content.prefabs).chain_ready() {
                debug!(effect = %path, "a mob's zone spawn's effect the engine does not run whole");
                continue;
            }
            let applied = self.apply((id, caster, None), path, Via::Applier, now);
            events.extend(applied.events);
            events.extend(self.run_spawns(blocks, applied.spawns, now));
        }
        let ents = &mut self.ents;
        let (Some(mind), Some(vitals), Some(before)) =
            (ents.brain.get(&id), ents.vitals.get_mut(&id), before)
        else {
            return events;
        };
        let changed = vitals.max != before.max;
        if changed {
            let share = before.now() / before.max;
            *vitals = Vitals::born(vitals.max * share, vitals.max).unwrap_or(*vitals);
        }
        let health = vitals.now();
        if health == mind.view.health {
            return events;
        }
        if changed {
            let told = now + content.data.tuning().ai.transform_period;
            self.health_due.push((told, id));
        } else {
            events.extend(self.to_all(&WorldEvent::MobHealth { mob: id, health }));
        }
        events
    }

    /// The health of each live mob due to be told by `now` ([`Sim::mob_born`]), to every player
    /// present.
    pub(crate) fn born_health(&mut self, now: Instant) -> Vec<Outgoing> {
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.health_due)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        self.health_due = later;
        let mut events = Vec::new();
        for (_, mob) in due {
            let vitals = self.ents.vitals.get(&mob).filter(|vitals| vitals.alive());
            if let Some(health) = vitals.map(Vitals::now) {
                events.extend(self.to_all(&WorldEvent::MobHealth { mob, health }));
            }
        }
        events
    }

    /// The mob `id`'s sheet with `mods` under `key` (`MobSheet::set_effect`): its speed, its most
    /// ([`crate::mobs::sheet::MobSheet::most`]) and its health follow, a minion's rise raising its health
    /// (INFERRED), a mob's keeping its share where a MaxHealth mod that came or went rescales
    /// ([`crate::mobs::sheet::RESCALES_HEALTH`]); `None` for neither.
    pub(crate) fn set_mob_mods(
        &mut self,
        id: EntityId,
        key: EntityId,
        mods: Vec<MobModifier>,
    ) -> Option<SheetChange> {
        if let Some(minion) = self.ents.minion.get_mut(&id) {
            let mut change = minion.sheet.set_effect(key, mods);
            if let Some(walker) = &mut minion.walker {
                change.size = walker.pace(walker.slow(), &minion.sheet);
            }
            let born = self.ents.stats.get(&id).map(|stats| stats.stat(MAX_HEALTH));
            if let (Some(born), Some(vitals)) = (born, self.ents.vitals.get_mut(&id)) {
                vitals.grow(minion.sheet.most(f64::from(born)));
            }
            return Some(change);
        }
        let mind = self.ents.brain.get_mut(&id)?;
        let rescales = mind.sheet.rescales(key)
            || (mods.iter()).any(|entry| crate::mobs::sheet::rescales(&entry.modifier));
        let change = mind.sheet.set_effect(key, mods);
        mind.ai.set_speed_factor(mind.sheet.movement_factor());
        let most = mind.sheet.most(mind.view.max_health);
        if let Some(vitals) = self.ents.vitals.get_mut(&id) {
            // One that rescales keeps its share of its most (crate::mobs::sheet::RESCALES_HEALTH).
            let share = vitals.now() / vitals.max;
            let rescaled = rescales.then(|| Vitals::born(most * share, most)).flatten();
            match rescaled {
                Some(rescaled) if most.is_finite() && most > 0.0 => *vitals = rescaled,
                _ => vitals.follow(most),
            }
        }
        Some(change)
    }
}

mod show;

#[cfg(test)]
mod tests;

// the stun, the damage over time and the shield
mod aura;
mod dot;
mod drain;
mod kinds;
mod leech;
mod listener;
mod periodic;
mod pickups;
mod pull;
#[cfg(test)]
pub(crate) use pickups::MAX_PICKUPS;
pub(crate) use pickups::Pickup;
mod scale;
mod shaped;
mod shield;
mod stun;
mod taunt;
mod tiers;
mod trigger;

pub(crate) use dot::{EFFECT_HIT_FLAG, EffectHit, MAX_EFFECT_HITS};
pub(crate) use shaped::Wearing;
pub(crate) use shield::Incoming;
pub(crate) use stun::STUN_AI_FLAG;
pub(crate) use trigger::Heard;
