//! The mobs an admin's `!spawn` brings into being, born from the install's prefabs.
//!
//! A mob comes into being from the client's own prefab: a form-A `WORLD_SPAWN_ENTITY` names its
//! asset path, the client builds the entity from `prefabs/<path>.binfab`, and field 1 carries the
//! components it then reads over the prefab's (OBSERVED, docs/research/s7-spawn-and-chat.md
//! sections 2.1 and 3.2). A field the birth leaves out keeps the prefab's value, and so does every
//! element of a vector the birth changes in part (FACT, docs/research/protocol-map/encoding.md
//! section 3).
//!
//! [`MobCatalog::birth`] builds the override list with libretrv-entity's [`Body`] and [`Delta`],
//! checked against the component schema: the eight components of S1's two births of these mobs,
//! the hub fae's and a spider's, in their order ([`BIRTH_COMPONENTS`]; OBSERVED,
//! docs/research/s7-mob-assets.md section 5.4), with their values (s7-spawn-and-chat.md section
//! 3.2): the position (0x2E f0, f1 a thrown one's launch, and f6 the facing of one that tells
//! its level, where not 0); the prefab's 16 slots (0x16 f0, a delta) its brain's abilities
//! ([`MobPrefab::abilities`]; slot 0 the mob's attack, [`Mob::ability`], for a brain of none),
//! each under the id given with the override 0x62 {f22 1}, and f1 1; the home block and yaw (0x56
//! f15, f26), the name where the birth gives one (f4), the level where it tells one (f10, a
//! tiered mob's zone level, a Titan's and its summons') and its AI flags where they are not 0 (f17, a
//! `norotate` prefab's 8; OBSERVED in the Hydrakken's spawn); the biome tag and
//! the tags the birth adds (0xD4 f1, [`HUB_TAG`] in the hub); a boss's modifications' entries
//! (0x102 f0, [`libretrv_world::MobView::affixes`], [`affix_entries`]); the data's birth stats
//! under the
//! mob's own told ones ([`libretrv_world::MobView::told`]: a tiered mob's physical, spell, stability,
//! stat 12 and any Dark, mob_tiers.yaml; a Titan's and its summons' own numbers), MovementSpeed
//! the mob's speed and MaxHealth its health (0x0E f0, a delta of 47), its own effects' mods (f1,
//! [`libretrv_world::MobView::mods`]); the health with them (0x02 f22); the
//! behaviour host's 59, the registry index of 0x76 (0xDE f1); and 0x76's states 1 `idlewander`, 2
//! the mob's attack state ([`Mob::attack_state`]), 3 `heal` and 6 `return`, a `meleeBoss`'s 1 and
//! 6 `idlewander` and 2 `meleeattack` (`BOSS_STATES`), a birth whose brain stands its class's own
//! (`BRAIN_STATES`: a `turret`'s or an `immobile`'s, [`MobView::stance`]). A mob whose prefab holds another
//! team than its side ([`MobView::team`], the mobs' [`protocol::MOB_TEAM`] but for a delve's NPC,
//! which keeps its prefab's) also gets 0x0C f1 its side (ours: the greybox hoppet and howlug
//! prefabs hold the players'; OBSERVED: no 0x0C in the delve NPCs' births). The rest is the
//! prefab's; 0x16 and 0x0E go as deltas, since whole vectors would zero the prefab's other stats
//! and rewrite its 15 empty slots (OBSERVED). What the 0x62 override and the slot's f1 do is
//! UNKNOWN. A zone spawn's mob gets 0x0C f0 its owner and f2 where it came from, f1 the
//! mobs' team only where its prefab holds another (OBSERVED 8 of 8 in hub-world: the affix spiders
//! and bees, the robot boss's copies).
//!
//! [`MobCatalog::activation`] is the update the official server sent these births about 40 ms
//! later ([`protocol::ACTIVATION_DELAY`]), the same 60 bytes for seven mob types (OBSERVED,
//! s7-spawn-and-chat.md section 4.1): 0x58 section 0 f0 8 (standing), 0x26 f1 0, 0x0E f1 entry 0
//! the `npcmovement` slow, and 0x76 section 0 f0 1 (`idlewander`). The client never writes the
//! two section-0 fields (flag 0x1) and reads them in a mob's spawn and its updates (FACT,
//! encoding.md section 3), so they go through [`Delta::set_observed`]. A Pinnacle's Titan born
//! fighting, whose birth's frame added the slow ([`protocol::mob_awoke`]), gets
//! [`MobCatalog::fighting_activation`] at the next tick instead: the slow off and 0x76 in its
//! attack state (OBSERVED 103-463 capture, 7 of 8 Titans). A mob whose brain stands gets
//! [`MobCatalog::standing_activation`], with no slow (OBSERVED delves capture: 118 of 118 turrets
//! and 10 of 10 NPCs).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{PartEntry, Prefab, Prefabs, RigPiece, prefab_key};
use libretrv_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val, wires};
use libretrv_world::MobView;
use libretrv_world::data::{Data, Mob, MobId};
pub use libretrv_world::mobs::CREATURE_KIND;
use libretrv_world::mobs::Stance;

use super::built::STAT_COUNT;
use super::costume::ATTACHMENTS;
use super::look::Part;
use crate::protocol;

/// The ability slots of a mob's 0x16 f0 (OBSERVED: in the prefab of every mob of the roster
/// and in both captured births, s7-mob-assets.md section 5.4).
pub const MOB_SLOTS: u64 = 16;

/// The stats of 0x0E f0, the client's stat types (FACT, docs/research/protocol-map/entities.md
/// section 5; OBSERVED 47 in every mob prefab of the roster and both captured births).
pub const MOB_STATS: u64 = STAT_COUNT as u64;

/// The biome tag of a mob born in the hub (OBSERVED: the hub's own fae carry it, while the
/// adventure world's mobs carried `highlands`, s7-spawn-and-chat.md sections 2.3 and 3.2).
pub const HUB_TAG: &str = "hub";

/// The components a birth names, in their order (OBSERVED in both captured births,
/// s7-mob-assets.md section 5.4).
pub const BIRTH_COMPONENTS: [u64; 8] = [
    wires::TRANSFORM,
    wires::ABILITY_SLOTS,
    wires::AI,
    wires::TAGS,
    wires::STATS,
    wires::HEALTH,
    wires::BEHAVIOUR_HOST,
    wires::BEHAVIOUR,
];

/// The components of the activation, in their order (OBSERVED, s7-spawn-and-chat.md section 4.1).
pub const ACTIVATION_COMPONENTS: [u64; 4] = [
    wires::LOCOMOTION,
    wires::GROUND,
    wires::STATS,
    wires::BEHAVIOUR,
];

/// The stat a birth sets to the mob's health, its MaxHealth, which the health equals (OBSERVED:
/// 1,100 in the fae's births and 825 in the firefly's).
const MAX_HEALTH_STAT: u64 = 2;

/// The stat a birth sets to the mob's speed ([`MobView::speed`]): MovementSpeed (FACT, the
/// client's stat types).
const MOVEMENT_SPEED_STAT: u64 = 8;

/// The component of the ability entity a birth overrides, and its override: f22 1 (OBSERVED;
/// what it does is UNKNOWN). The schema gives 0x62 f22 as an enum
/// (flag 0x200, default -1) without a meaning.
const ABILITY_COMPONENT: u64 = 0x62;
const ABILITY_F22: i64 = 1;

/// The ability slot's f1 (OBSERVED 1; what it does is UNKNOWN).
const SLOT_F1: i64 = 1;

/// The AI states a birth adds to 0x76's map, by key, but the attack state of key 2, the mob's own
/// ([`Mob::attack_state`]; OBSERVED).
const STATES: [(u64, &str); 3] = [(1, "idlewander"), (3, "heal"), (6, "return")];

/// A `meleeBoss`'s states, a Titan's, which a birth adds in place of [`STATES`] and the attack
/// state (FACT `FUN_14074d7d0`; OBSERVED 103-463 capture: 3 states of names 10, 11 and
/// 10 characters long in 6 of 6 Titans' births).
const BOSS_STATES: [(u64, &str); 3] = [(1, "idlewander"), (2, "meleeattack"), (6, "idlewander")];

/// A creature's box, 0x2A (FACT, its f0 width, height and depth).
const BOX: u64 = 0x2a;

/// The effects component, whose f0 map a boss's modifications' entries go in ([`affix_entries`]).
const EFFECTS: u64 = 0x102;

/// A boss modification's entry's prefab, and its look component (OBSERVED gap-1-9 §4).
const AFFIX_PREFAB: &str = "abilities/npc/affixes/affix";
const AFFIX_LOOK: u64 = 0x14C;

/// A boss modification's entry's s0 f1 (OBSERVED: 33 in every form-A entry, 110 of 110 in DW conn
/// 4 and 6; its meaning UNKNOWN, an id of the server's own as a hit's source).
const AFFIX_SOURCE: i64 = 33;

/// The key of the attack state in 0x76's map (OBSERVED: `meleeattack` or `shootattack`).
const ATTACK_STATE: u64 = 2;

/// The activation's 0x58 locomotion state: 8, standing, as at every stop of a mob (OBSERVED,
/// docs/research/s8-mob-motion.md section 3.3).
const STANDING: i64 = 8;

/// The activation's 0x26 f1: 0, where the prefab holds the client's default 65,535 (OBSERVED;
/// INFERRED: the mob is active).
const GROUND_F1: i64 = 0;

/// The activation's 0x76 state key: 1, `idlewander` (OBSERVED).
const IDLE: i64 = 1;

/// A born-fighting activation's 0x76 state key: 2, the attack state (OBSERVED 103-463
/// capture, the Daughter's).
const FIGHTING: i64 = ATTACK_STATE as i64;

/// A birth and an activation fit the classes of the committed component schema (unit-tested).
const FORMS: &str = "a mob's birth and activation fit the component schema";

/// Why a mob of the roster cannot be born from its prefab ([`MobCatalog::of`]). The texts
/// name the prefab, a component and counts, which are game content, and read after "`<name>`
/// cannot be spawned: ".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MobRefusal {
    /// The install has no such prefab.
    #[error("its prefab {path} is not in the install")]
    Missing {
        /// The prefab's path in the install.
        path: String,
    },
    /// The prefab cannot be read.
    #[error("its prefab {path} does not read: {why}")]
    Unreadable {
        /// The prefab's path in the install.
        path: String,
        /// What failed.
        why: String,
    },
    /// The prefab is an entity of another kind than a creature.
    #[error("its prefab {path} is an entity of kind {kind:#04x}, not a creature (0x58)")]
    NotACreature {
        /// The prefab's path in the install.
        path: String,
        /// Its kind byte.
        kind: u8,
    },
    /// The prefab lacks a component the birth writes over.
    #[error("its prefab {path} has no component {wire:#x}, which the birth writes over")]
    NoComponent {
        /// The prefab's path in the install.
        path: String,
        /// The component.
        wire: u64,
    },
    /// A vector the birth changes in part holds another count than in the births S1 showed.
    #[error(
        "its prefab {path} holds {found} elements in field 0 of component {wire:#x}, not {expected}"
    )]
    Count {
        /// The prefab's path in the install.
        path: String,
        /// The component.
        wire: u64,
        /// The elements the prefab holds.
        found: usize,
        /// The elements the birth's delta carries.
        expected: u64,
    },
}

/// A mob whose birth can be built over its prefab: the counts of the vectors the birth changes in
/// part, as the prefab holds them, its slots' abilities and its team ([`MobCatalog::of`]).
#[derive(Debug, Clone, PartialEq)]
pub struct MobPrefab {
    /// The ability slots of 0x16 f0.
    pub slots: u64,
    /// The stats of 0x0E f0.
    pub stats: u64,
    /// The abilities of its slots from 0, [`prefab_key`]ed (OBSERVED: the official slots' paths
    /// were lowercase): slot `i` holds the `i`th distinct ability of its ability sequences, 0x56
    /// f19 (FACT `FUN_14077a9e0`).
    pub abilities: Vec<String>,
    /// Its team, 0x0C f1, the client's default 0 when the prefab has none. A birth gives a mob
    /// whose team is not [`protocol::MOB_TEAM`] the mobs' team (module docs).
    pub team: i64,
    /// Whether its brain is a `meleeBoss`'s, a Titan's, whose 0x76 map holds three states (module
    /// docs).
    pub boss: bool,
    /// The scale it is drawn at, 0x2E f4 (1 where it has none), which an affixed birth scales
    /// ([`MobView::scale`]).
    pub scale: f32,
    /// Its box, 0x2A f0, if it has one, which an affixed birth scales too.
    pub bounds: Option<[f32; 3]>,
    /// The component and states of a brain that runs on a component of its own, 0x21A, a
    /// `skittish`'s or a `wanderer`'s ([`own_states_wire`]), which an own-prefab birth that walks
    /// takes in place of 0x76's ([`delve_birth`]); `None` for a roster mob's.
    pub own_states: Option<(u64, StatesNamed)>,
}

impl MobPrefab {
    /// The counts of the births S1 showed and the mobs' team, which the roster's prefabs hold
    /// (OBSERVED in the install; the team 39 of 41).
    pub const OBSERVED: Self = Self {
        slots: MOB_SLOTS,
        stats: MOB_STATS,
        abilities: Vec::new(),
        team: protocol::MOB_TEAM,
        boss: false,
        scale: 1.0,
        bounds: None,
        own_states: None,
    };

    /// What a birth needs of `prefab`, at `path` in the install, if one can be built over it
    /// (module docs).
    fn of(path: &str, prefab: &Prefab) -> Result<Self, MobRefusal> {
        if prefab.kind != CREATURE_KIND {
            return Err(MobRefusal::NotACreature {
                path: path.to_owned(),
                kind: prefab.kind,
            });
        }
        // Every component the birth writes over, which is all but the state machine: no mob
        // prefab holds it (OBSERVED, s7-mob-assets.md section 5.4).
        if let Some(wire) = BIRTH_COMPONENTS
            .into_iter()
            .filter(|wire| *wire != wires::BEHAVIOUR)
            .find(|wire| !prefab.has(*wire))
        {
            return Err(MobRefusal::NoComponent {
                path: path.to_owned(),
                wire,
            });
        }
        let count = |wire: u64, found: Option<usize>, expected: u64| {
            let found = found.unwrap_or(0);
            if u64::try_from(found).is_ok_and(|found| found == expected) {
                Ok(expected)
            } else {
                Err(MobRefusal::Count {
                    path: path.to_owned(),
                    wire,
                    found,
                    expected,
                })
            }
        };
        let stats = prefab.stats.as_ref().map(Vec::len);
        Ok(Self {
            slots: count(wires::ABILITY_SLOTS, prefab.slots, MOB_SLOTS)?,
            stats: count(wires::STATS, stats, MOB_STATS)?,
            abilities: prefab
                .brain_abilities()
                .into_iter()
                .map(prefab_key)
                .collect(),
            team: prefab.team.unwrap_or(0),
            boss: (prefab.behaviour.as_ref()).is_some_and(|brain| brain.is("meleeBoss")),
            scale: prefab.scale.unwrap_or(1.0),
            bounds: prefab.bounds,
            own_states: None,
        })
    }

    /// The component that runs its states and the states of its map, by key: 0x76's, its attack
    /// state `attack` where it is neither a `meleeBoss` nor a birth whose brain stands in `stance`
    /// ([`MobView::stance`], module docs), nor one that walks on its brain's own
    /// ([`MobPrefab::own_states`]).
    fn states<'a>(&self, attack: &'a str, stance: Stance) -> (u64, Vec<(u64, &'a str)>) {
        if self.boss {
            return (wires::BEHAVIOUR, BOSS_STATES.to_vec());
        }
        if let Some(named) = standing_states(stance) {
            return (wires::BEHAVIOUR, named.to_vec());
        }
        if let Some((wire, named)) = self.own_states {
            return (wire, named.to_vec());
        }
        let mut named = STATES.to_vec();
        named.push((ATTACK_STATE, attack));
        named.sort_by_key(|(key, _)| *key);
        (wires::BEHAVIOUR, named)
    }

    /// The override list of `data`'s `mob` born as `view` says, with the biome tag `tag` (module
    /// docs), its modifications' entries started at the world clock's 0.
    fn birth(&self, data: &Data, mob: MobId, view: &MobView, tag: &str) -> Vec<u8> {
        self.birth_at(data, mob, view, tag, &|_| 0.0)
    }

    /// [`MobPrefab::birth`], its modifications' entries started at their starts on `clock`.
    fn birth_at(
        &self,
        data: &Data,
        mob: MobId,
        view: &MobView,
        tag: &str,
        clock: Clock,
    ) -> Vec<u8> {
        self.build_birth(data, data.mob(mob), view, (Some(tag), clock))
            .expect(FORMS)
    }

    /// The override list of `mob` born as `view` says (module docs), with the biome tag `tag`;
    /// a delve mob's without one ([`delve_birth`]); its modifications' entries started at their
    /// starts on `clock`.
    fn build_birth(
        &self,
        data: &Data,
        mob: &Mob,
        view: &MobView,
        (tag, clock): (Option<&str>, Clock),
    ) -> Result<Vec<u8>, BuildError> {
        let mut transform = Body::new(wires::TRANSFORM)?;
        transform.set(0, Val::Floats(view.position.to_vec()))?;
        // A birth that tells its level, a tiered mob's or a Titan's and its summons', tells its
        // facing here too where it is not 0, as its 0x56 f26 (OBSERVED: aw 226 of 226 and na 14
        // of 14 tiered form-A births, none at 0; the 103-463 capture's Titans and summons alike).
        // A Novice one does not (ours: 10 of 309 official ones did).
        if view.level.is_some() && view.yaw != 0.0 {
            transform.set(6, Val::Floats(protocol::yaw_quaternion(view.yaw).to_vec()))?;
        }
        // A thrown one's launch (OBSERVED 103-463 capture: the Pinata God's minions).
        if view.velocity != [0.0; 3] {
            transform.set(1, Val::Floats(view.velocity.to_vec()))?;
        }
        // An affixed one's size, drawn and its box (OBSERVED, the Radiant Giants at 1.5: 0x2E f4
        // 1.23 over the prefab's 0.82, 0x2A f0 1.5 times its; ours to leave 0x0A as it is).
        let affixed = view.scale.is_finite() && view.scale > 0.0 && view.scale != 1.0;
        let scaled = affixed.then_some(view.scale);
        if let Some(scale) = scaled {
            transform.set(4, Val::F32(self.scale * scale))?;
        }
        let bounds = scaled.zip(self.bounds);
        let bounds = bounds.map(|(scale, bounds)| bounds.map(|side| side * scale));
        let mut abilities = Delta::new(wires::ABILITY_SLOTS)?;
        let first = self.abilities.first().unwrap_or(&mob.ability);
        abilities.set_index(0, self.slots, 0, slot(first, view.ability.0)?)?;
        // Its other slots' abilities, each under an id of its own.
        // A boss modification's past them name their own (libretrv_world::MobView::added).
        for &(index, id) in &view.slots {
            let added = view.added.iter().find(|(slot, _)| *slot == index);
            let added = added.map(|(_, path)| prefab_key(path));
            let Some(path) = (self.abilities.get(usize::from(index))).or(added.as_ref()) else {
                continue;
            };
            if u64::from(index) >= self.slots || index == 0 {
                continue;
            }
            abilities.set_index(0, self.slots, u64::from(index), slot(path, id.0)?)?;
        }
        let slots = abilities;
        let mut ai = Body::new(wires::AI)?;
        ai.set(15, Val::Ints(view.home.map(i64::from).to_vec()))?
            .set(26, Val::F32(view.yaw))?;
        if let Some(name) = &view.name {
            ai.set(4, Val::Str(name.clone()))?;
        }
        if let Some(level) = view.level {
            ai.set(10, Val::Int(level.into()))?;
        }
        if view.ai_flags != 0 {
            ai.set(17, Val::Int(view.ai_flags))?;
        }
        let mut tags = Body::new(wires::TAGS)?;
        let added = view.tags.iter().map(|added| Val::Str(added.clone()));
        let biome = tag.map(|tag| Val::Str(tag.to_owned()));
        tags.set(1, Val::List(biome.into_iter().chain(added).collect()))?;
        let mut stats = Delta::new(wires::STATS)?;
        let told = view.told.iter().map(|&(stat, value)| (stat as u64, value));
        // A delve mob's names only the stats that differ from its prefab's, its health and speed
        // among them (OBSERVED gap-2-10 §4.1: a sparse delta equal to its full-form siblings').
        let base: BTreeMap<u64, f32> = if tag.is_some() {
            let mut base = data.birth_stats().clone();
            base.extend(told);
            base.insert(MAX_HEALTH_STAT, view.max_health as f32);
            base.insert(MOVEMENT_SPEED_STAT, view.speed);
            base
        } else {
            told.collect()
        };
        for (index, value) in base {
            stats.set_index(0, self.stats, index, Val::F32(value))?;
        }
        // Its own effects' mods, with the health they give it (libretrv_world::MobView::mods).
        if !view.mods.is_empty() {
            for (key, entry) in &view.mods {
                let entry = protocol::ModifierEntry {
                    key: *key,
                    stat: entry.modifier.stat,
                    op: entry.modifier.op,
                    amount: entry.modifier.amount,
                    label: &entry.modifier.label,
                    source: entry.source,
                    flags: entry.modifier.flags,
                };
                stats.insert_entry(1, *key, protocol::modifier_entry(&entry))?;
            }
            stats.map_count(1, view.mods.len() as u64)?;
        }
        let mut health = Body::new(wires::HEALTH)?;
        health.set(22, Val::F64(view.health))?;
        // 0xDE f1 names the component that runs its states by its registry index, half its wire
        // id (FACT encoding.md section 3; OBSERVED 59 for 0x76, 269 for a critter's 0x21A).
        let (wire, named) = self.states(&mob.attack_state, view.stance);
        let mut host = Body::new(wires::BEHAVIOUR_HOST)?;
        host.set(1, Val::Int((wire / 2) as i64))?;
        let states = states(wire, &named)?;
        let mut run = UpdateBuilder::new();
        run.push(&transform)
            .push_delta(&slots)
            .push(&ai)
            .push(&tags);
        // Its modifications' entries after its tags (OBSERVED gap-1-9 §4, the form-A births).
        if let Some(entries) = affix_entries(view, clock)? {
            run.push_delta(&entries);
        }
        run.push_delta(&stats)
            .push(&health)
            .push(&host)
            .push_delta(&states);
        if let Some(bounds) = bounds {
            let mut size = Body::new(BOX)?;
            size.set(0, Val::Floats(bounds.to_vec()))?;
            run.push(&size);
        }
        // Its side where its prefab holds another (module docs).
        let side = (self.team != view.team).then_some(view.team);
        if let Some(owner) = view.owner {
            // A zone spawn's mob names its owner in f0, and in f2 where it came from, else its
            // owner (OBSERVED, the affix summons; the 103-463 capture, the
            // Hydrakken's pool snakes their pool), and f1 its side only where its prefab
            // holds another; the ids' eight bytes as they are.
            let from = view.from.unwrap_or(owner);
            let mut team = Body::new(wires::TEAM)?;
            team.set(0, Val::I64(owner.0 as i64))?;
            if let Some(side) = side {
                team.set(1, Val::I64(side))?;
            }
            team.set(2, Val::I64(from.0 as i64))?;
            run.push(&team);
        } else if let Some(side) = side {
            let mut team = Body::new(wires::TEAM)?;
            team.set(1, Val::I64(side))?;
            run.push(&team);
        }
        Ok(run.bytes())
    }
}

/// The mobs of the data's roster, each with what its birth needs of its prefab or the reason it
/// cannot be born (module docs).
#[derive(Debug, Clone)]
pub struct MobCatalog {
    data: Arc<Data>,
    mobs: BTreeMap<MobId, Result<MobPrefab, MobRefusal>>,
}

impl MobCatalog {
    /// What the birth of every mob of `data`'s roster needs of its prefab in `prefabs`, or why it
    /// cannot be born ([`MOB_SLOTS`], [`MOB_STATS`]).
    #[must_use]
    pub fn of(prefabs: &Prefabs, data: &Arc<Data>) -> Self {
        let mobs = data
            .roster()
            .map(|(id, mob)| {
                let path = prefab_path(mob);
                let key = prefab_key(&mob.prefab);
                let prefab = match prefabs.get(&key) {
                    Some(prefab) => MobPrefab::of(&path, prefab),
                    None if prefabs.unreadable().any(|unreadable| unreadable == key) => {
                        let why = "it is not an entity prefab".to_owned();
                        Err(MobRefusal::Unreadable { path, why })
                    }
                    None => Err(MobRefusal::Missing { path }),
                };
                (id, prefab)
            })
            .collect();
        Self {
            data: Arc::clone(data),
            mobs,
        }
    }

    /// The ability of slot `slot` of `mob`'s prefab ([`MobPrefab::abilities`]).
    #[must_use]
    pub fn slot_ability(&self, mob: MobId, slot: u8) -> Option<String> {
        let prefab = self.prefab(mob).ok()?;
        prefab.abilities.get(usize::from(slot)).cloned()
    }

    /// Every mob of the built-in roster with the counts of the births S1 showed
    /// ([`MobPrefab::OBSERVED`]), without an install: for tests.
    #[must_use]
    pub fn synthetic() -> Self {
        let data = Arc::clone(Data::builtin());
        let mobs = data
            .roster()
            .map(|(id, _)| (id, Ok(MobPrefab::OBSERVED)))
            .collect();
        Self { data, mobs }
    }

    /// What the birth of `mob` needs of its prefab, or why it cannot be born.
    ///
    /// # Errors
    ///
    /// The [`MobRefusal`] of its prefab.
    ///
    /// # Panics
    ///
    /// For a mob of other data than the catalog's.
    pub fn prefab(&self, mob: MobId) -> Result<MobPrefab, MobRefusal> {
        self.mobs[&mob].clone()
    }

    /// The mobs that can be born, in the roster's order.
    pub fn spawnable(&self) -> impl Iterator<Item = &Mob> + '_ {
        self.mobs
            .iter()
            .filter(|(_, prefab)| prefab.is_ok())
            .map(|(id, _)| self.data.mob(*id))
    }

    /// The mobs that cannot, with the reasons, in the roster's order.
    pub fn refused(&self) -> impl Iterator<Item = (&Mob, &MobRefusal)> + '_ {
        self.mobs.iter().filter_map(|(id, prefab)| {
            let refusal = prefab.as_ref().err()?;
            Some((self.data.mob(*id), refusal))
        })
    }

    /// The override list of `mob`'s `WORLD_SPAWN_ENTITY`, born at `position` on the home block
    /// `home`, facing `yaw`, as the module docs say ([`BIRTH_COMPONENTS`]).
    ///
    /// # Errors
    ///
    /// The [`MobRefusal`] of a mob that cannot be born ([`MobCatalog::prefab`]).
    pub fn birth(
        &self,
        mob: MobId,
        ability: u64,
        position: [f32; 3],
        home: [i32; 3],
        yaw: f32,
        tag: &str,
    ) -> Result<Vec<u8>, MobRefusal> {
        let view = plain_view(&self.data, mob, ability, position, home, yaw);
        self.birth_of(mob, &view, tag)
    }

    /// [`MobCatalog::birth`] as `view` says: its place, its ability ids, its health, its speed,
    /// and the tags and the name its birth adds.
    ///
    /// # Errors
    ///
    /// As [`MobCatalog::birth`].
    pub fn birth_of(&self, mob: MobId, view: &MobView, tag: &str) -> Result<Vec<u8>, MobRefusal> {
        Ok(self.prefab(mob)?.birth(&self.data, mob, view, tag))
    }

    /// [`MobCatalog::birth_of`], its modifications' entries started at their starts on `clock`,
    /// the world clock (its 0x102 entries' s0 f5).
    ///
    /// # Errors
    ///
    /// As [`MobCatalog::birth`].
    pub fn birth_at(
        &self,
        mob: MobId,
        view: &MobView,
        tag: &str,
        clock: &dyn Fn(Instant) -> f64,
    ) -> Result<Vec<u8>, MobRefusal> {
        Ok(self
            .prefab(mob)?
            .birth_at(&self.data, mob, view, tag, clock))
    }

    /// The activation update's field 1, the same for every mob that walks: the components of
    /// [`ACTIVATION_COMPONENTS`], built as the module docs say, its walking slow `data`'s.
    #[must_use]
    pub fn activation(data: &Data) -> Vec<u8> {
        let slow = Slow::On(data.tuning().ai.walk_slow);
        build_activation(slow, false, wires::BEHAVIOUR, None).expect(FORMS)
    }

    /// The activation update's field 1 of a mob born fighting (module docs).
    #[must_use]
    pub fn fighting_activation() -> Vec<u8> {
        build_activation(Slow::Off, true, wires::BEHAVIOUR, None).expect(FORMS)
    }

    /// The activation update's field 1 of a mob whose brain stands, a `turret`'s or an
    /// `immobile`'s ([`Stance`]), born `fighting` or not, carrying `effects` where given
    /// ([`MobCatalog::activation_with`]): its parts without 0x0E, as it holds no walking slow
    /// (OBSERVED delves capture: 0x58, 0x26 and 0x76 in 118 of 118 spitsFire turrets'
    /// activations, a 0x102 after the 0x26 in 8 of them, and in Pell's 9 of 9).
    #[must_use]
    pub fn standing_activation(fighting: bool, effects: Option<&Delta>) -> Vec<u8> {
        build_activation(Slow::Untouched, fighting, wires::BEHAVIOUR, effects).expect(FORMS)
    }

    /// [`MobCatalog::activation`], or [`MobCatalog::fighting_activation`], carrying `effects`,
    /// the 0x102 delta of what its birth's frame added, after the 0x26 (OBSERVED delves capture:
    /// 0x58, 0x26, 0x102, 0x0E, 0x76 in one update for every asset birth activated in its own
    /// frame that took effects there, 41 of 41; those activated later, turrets and chickens, took
    /// theirs in updates of their own).
    #[must_use]
    pub fn activation_with(data: &Data, fighting: bool, effects: &Delta) -> Vec<u8> {
        let slow = if fighting {
            Slow::Off
        } else {
            Slow::On(data.tuning().ai.walk_slow)
        };
        build_activation(slow, fighting, wires::BEHAVIOUR, Some(effects)).expect(FORMS)
    }

    /// A minion's activation update's field 1: the mobs' without 0x0E (OBSERVED, 12 of 12 plants
    /// in the chloromancer golden).
    #[must_use]
    pub fn minion_activation() -> Vec<u8> {
        build_activation(Slow::Untouched, false, wires::BEHAVIOUR, None).expect(FORMS)
    }

    /// How many states the 0x76 map of `mob`'s birth in `stance` holds (module docs); a mob that
    /// cannot be born has an ordinary mob's.
    #[must_use]
    pub fn state_count(&self, mob: MobId, stance: Stance) -> u64 {
        let held = self.mobs.get(&mob).and_then(|prefab| prefab.as_ref().ok());
        held.map_or(STATES.len() + 1, |prefab| prefab.states("", stance).1.len()) as u64
    }

    /// A walking minion's activation update's field 1: a mob's, on the state component of the
    /// class `brain` ([`minion_states_wire`]; OBSERVED 24 of 24 in the new capture).
    #[must_use]
    pub fn walker_activation(data: &Data, brain: &str) -> Vec<u8> {
        let slow = Slow::On(data.tuning().ai.walk_slow);
        build_activation(slow, false, minion_states_wire(brain), None).expect(FORMS)
    }

    /// [`MobCatalog::activation`], [`MobCatalog::fighting_activation`] or
    /// [`MobCatalog::activation_with`] of a mob whose states run on `wire`: 0x76, or a cave
    /// critter's 0x21A ([`own_states_wire`]; OBSERVED gap-1-9 §5, the first update after its
    /// birth).
    #[must_use]
    pub fn activation_on(
        data: &Data,
        fighting: bool,
        wire: u64,
        effects: Option<&Delta>,
    ) -> Vec<u8> {
        let slow = if fighting {
            Slow::Off
        } else {
            Slow::On(data.tuning().ai.walk_slow)
        };
        build_activation(slow, fighting, wire, effects).expect(FORMS)
    }
}

/// The override list of a delve mob's form-A `WORLD_SPAWN_ENTITY` over its own prefab `prefab`
/// (D3a; OBSERVED gap-2-10 §4.1, a monolith pack's 0x2E {f0, f6}, 0x16, 0x56 {f10, f15, f26},
/// 0xD4 f1, 0x0E, 0x02 {f22}, 0xDE {f1 59}, 0x76): a roster mob's birth (module docs) as its
/// prefab stands ([`libretrv_world::delves::births::mob_of`]), but 0xD4 its own tags alone, no
/// biome tag, and 0x0E f0 its told stats alone ([`MobView::told`], those that differ from its
/// prefab's).
///
/// # Errors
///
/// The [`MobRefusal`] of a prefab no birth can be built over.
pub fn delve_birth(data: &Data, prefab: &Prefab, view: &MobView) -> Result<Vec<u8>, MobRefusal> {
    let mut shape = MobPrefab::of(&prefab.path, prefab)?;
    shape.own_states = own_states(prefab);
    let mob = libretrv_world::delves::births::mob_of(prefab);
    Ok(shape
        .build_birth(data, &mob, view, (None, &|_| 0.0))
        .expect(FORMS))
}

/// The world clock's seconds at an instant of the instance's clock.
type Clock<'a> = &'a dyn Fn(Instant) -> f64;

/// The 0x102 delta of `view`'s boss modifications' entries ([`MobView::affixes`]), their starts on
/// `clock`; `None` for a birth of none. Each goes in f0 under its effect id: the prefab
/// [`AFFIX_PREFAB`] with its trigger component (s0 f0 the boss, f1 [`AFFIX_SOURCE`], f5 the
/// start, s2 its entry's), its look (0x14C f0 the particle, f1 where it attaches and f3 0, or f2 a
/// pulse's tint) and 0x0C f1 the boss's side; the map's size after (OBSERVED gap-1-9 §4: 110 form-A
/// entries in DW conn 4 and 6, the entry's own section 1 and the trigger's ability left out).
///
/// # Errors
///
/// [`BuildError`] for an entry whose components the schema lacks.
fn affix_entries(view: &MobView, clock: Clock) -> Result<Option<Delta>, BuildError> {
    if view.affixes.is_empty() {
        return Ok(None);
    }
    let mut delta = Delta::new(EFFECTS)?;
    // Entity ids stay far below i64::MAX; `as` would wrap one above it.
    let signed = |id: u64| i64::try_from(id).unwrap_or(i64::MAX);
    for affix in &view.affixes {
        let entry = &affix.entry;
        let mut trigger = Body::new(entry.comp)?;
        trigger
            .set_in(0, 0, Val::I64(signed(view.entity.0)))?
            .set_in(0, 1, Val::I64(AFFIX_SOURCE))?
            .set_in(0, 5, Val::F64(clock(affix.start)))?;
        for (&num, &value) in &entry.s2 {
            trigger.set_in(2, num, Val::F64(value))?;
        }
        let mut look = Body::new(AFFIX_LOOK)?;
        look.set(0, Val::Str(entry.particle.clone()))?;
        if let Some(at) = &entry.at {
            look.set(1, Val::Str(at.clone()))?.set(3, Val::Int(0))?;
        }
        if let Some(tint) = entry.tint {
            look.set(2, Val::Color(u32::from_le_bytes(tint)))?;
        }
        let mut side = Body::new(wires::TEAM)?;
        side.set(1, Val::I64(view.team))?;
        let overrides = vec![
            (entry.comp, trigger.encode()),
            (AFFIX_LOOK, look.encode()),
            (wires::TEAM, side.encode()),
        ];
        let effect = Val::prefab_with(AFFIX_PREFAB, signed(affix.effect.0), overrides);
        delta.insert_entry(0, affix.effect.0, Val::Obj(Obj::new().with(0, effect)))?;
    }
    delta.map_count(0, view.affixes.len() as u64)?;
    Ok(Some(delta))
}

/// How many states the 0x76 map of a delve mob's birth over `prefab` in `stance` holds
/// ([`delve_birth`]): a `meleeBoss` brain's boss states, a brain's that stands its own, else a
/// mob's.
#[must_use]
pub fn delve_state_count(prefab: &Prefab, stance: Stance) -> u64 {
    let brain = prefab.behaviour.as_ref();
    let boss = brain.is_some_and(|brain| brain.is("meleeBoss"));
    let standing = standing_states(stance);
    match (standing, own_states(prefab)) {
        _ if boss => BOSS_STATES.len() as u64,
        (Some(named), _) | (None, Some((_, named))) => named.len() as u64,
        (None, None) => STATES.len() as u64 + 1,
    }
}

/// The component and states of `prefab`'s brain where it runs on 0x21A, a `skittish`'s or a
/// `wanderer`'s (FACT 0xDE f0; OBSERVED gap-1-9 §5: the cave critters' births and first updates
/// on 0x21A, 0xDE f1 269); `None` for any other.
fn own_states(prefab: &Prefab) -> Option<(u64, StatesNamed)> {
    let brain = prefab.behaviour.as_ref()?;
    brain_states(&brain.class).filter(|(wire, _)| *wire == wires::WANDER_BEHAVIOUR)
}

/// The component an own-prefab birth of `prefab` runs its states on ([`delve_birth`]): 0x21A
/// for a `skittish` or `wanderer` brain, else 0x76.
#[must_use]
pub fn own_states_wire(prefab: &Prefab) -> u64 {
    own_states(prefab).map_or(wires::BEHAVIOUR, |(wire, _)| wire)
}

/// The view of a birth of `data`'s `mob` at `position` on `home`, facing `yaw`, its slot 0's
/// ability of id `ability`, with its plain health ([`plain_health`]) and the data's speed, no
/// other slot's ids and nothing added ([`MobCatalog::birth`]).
pub(crate) fn plain_view(
    data: &Data,
    mob: MobId,
    ability: u64,
    position: [f32; 3],
    home: [i32; 3],
    yaw: f32,
) -> MobView {
    MobView {
        entity: libretrv_world::EntityId(0),
        ability: libretrv_world::EntityId(ability),
        kind: data.mob(mob).name.clone(),
        position,
        home,
        yaw,
        velocity: [0.0; 3],
        max_health: plain_health(data),
        health: plain_health(data),
        mods: Vec::new(),
        slots: Vec::new(),
        speed: data.tuning().ai.speed,
        told: Vec::new(),
        tags: Vec::new(),
        name: None,
        level: None,
        owner: None,
        from: None,
        ai_flags: 0,
        scale: 1.0,
        added: Vec::new(),
        affixes: Vec::new(),
        delve: None,
        team: protocol::MOB_TEAM,
        stance: Stance::Walks,
    }
}

/// The health of a plain birth (a test's, a puppet's) of `data`'s mobs: level 0's
/// (mob_tiers.yaml).
fn plain_health(data: &Data) -> f64 {
    data.mob_tier(libretrv_world::worlds::ZoneLevel::NOVICE)
        .health
}

/// The ability slot of `path` under the id `id`, with the override 0x62 {f22 1} and f1 1 (module
/// docs).
fn slot(path: &str, id: u64) -> Result<Val, BuildError> {
    let mut over = Body::new(ABILITY_COMPONENT)?;
    over.set(22, Val::Int(ABILITY_F22))?;
    // Entity ids stay far below i64::MAX; `as` would wrap one above it.
    let id = i64::try_from(id).unwrap_or(i64::MAX);
    let ability = Val::prefab_with(path, id, vec![(ABILITY_COMPONENT, over.encode())]);
    Ok(Val::Obj(
        Obj::new().with(0, ability).with(1, Val::Int(SLOT_F1)),
    ))
}

/// The states `named` of the state component `wire`, fresh entries of its one map, section 1's f0.
fn states(wire: u64, named: &[(u64, &str)]) -> Result<Delta, BuildError> {
    let mut states = Delta::new(wire)?;
    for &(key, name) in named {
        let state = Obj::new()
            .with(0, Val::Str(name.to_owned()))
            .with(1, Val::Obj(Obj::new()));
        states.insert_entry(0, key, Val::Obj(state))?;
    }
    Ok(states)
}

/// States by key, each with its name.
type StatesNamed = &'static [(u64, &'static str)];

/// A brain class, the component that runs its states, and the states it has in that component's
/// map, a minion's or a placed NPC's ([`placed_npc_behaviour`]): those the client builds from 0xDE
/// f0 itself (FACT `FUN_14074f4a0` for `turret`, `FUN_14074de00` for `immobile`, `FUN_14074daf0`
/// for `meleeBasic`, `FUN_14074eb30` for `minionMelee`), which the official birth carried (OBSERVED; INFERRED the last two's names). A
/// `throwerBasic`'s, a flask's floating eye's, are a mob's ([`STATES`] and its `throwattack`, FACT
/// `FUN_14074f380`, as the Titans' throwers are born; INFERRED on a minion). A
/// `minionShooter`'s, the Tomb Raiser's pet3's, are `minionMelee`'s with state 2 a `shootattack`
/// (FACT `FUN_14074ed20`; INFERRED its name, as a firefly's).
const BRAIN_STATES: [(&str, u64, StatesNamed); 8] = [
    (
        "turret",
        wires::BEHAVIOUR,
        &[
            (protocol::TURRET_IDLE, "idleimmobilehostile"),
            (protocol::TURRET_SHOOT, "shootattackimmobile"),
        ],
    ),
    (
        "immobile",
        wires::BEHAVIOUR,
        &[(1, "idleimmobile"), (8, "emote")],
    ),
    // An NPC that wanders: an Outpost Merchant's (FACT `FUN_14074f530`, its state 1 type 0 and 7
    // type 3, an `immobile`'s state 1; OBSERVED, c1's merchant born with these three names).
    (
        "wanderer",
        wires::WANDER_BEHAVIOUR,
        &[(1, "idlewander"), (7, "idleimmobile"), (8, "emote")],
    ),
    // A cave critter that flees, a froleek's, qubrik's or zepperay's (OBSERVED gap-1-9 §5: 0xDE f1
    // 269 and these three states on 0x21A at its birth).
    (
        "skittish",
        wires::WANDER_BEHAVIOUR,
        &[(1, "idlewanderescape"), (7, "idleimmobile"), (9, "escape")],
    ),
    (
        "meleeBasic",
        wires::BEHAVIOUR,
        &[
            (1, "idlewander"),
            (ATTACK_STATE, "meleeattack"),
            (3, "heal"),
            (6, "return"),
        ],
    ),
    (
        "throwerBasic",
        wires::BEHAVIOUR,
        &[
            (1, "idlewander"),
            (ATTACK_STATE, "throwattack"),
            (3, "heal"),
            (6, "return"),
        ],
    ),
    (
        "minionMelee",
        wires::MINION_BEHAVIOUR,
        &[
            (1, "idlewanderfollow"),
            (ATTACK_STATE, "meleeattack"),
            (5, "follow"),
            (8, "emote"),
        ],
    ),
    (
        "minionShooter",
        wires::MINION_BEHAVIOUR,
        &[
            (1, "idlewanderfollow"),
            (ATTACK_STATE, "shootattack"),
            (5, "follow"),
            (8, "emote"),
        ],
    ),
];

/// The states of a brain that stands, `stance`'s class's row of [`BRAIN_STATES`] (both on 0x76);
/// `None` for one that walks.
fn standing_states(stance: Stance) -> Option<StatesNamed> {
    let class = match stance {
        Stance::Turret => "turret",
        Stance::Immobile => "immobile",
        Stance::Walks => return None,
    };
    brain_states(class).map(|(_, named)| named)
}

/// The row of [`BRAIN_STATES`] of the class `brain`.
fn brain_states(brain: &str) -> Option<(u64, StatesNamed)> {
    BRAIN_STATES
        .iter()
        .find(|(class, ..)| class.eq_ignore_ascii_case(brain))
        .map(|&(_, wire, named)| (wire, named))
}

/// The component that runs the states of a minion's brain class `brain`: 0x76 but for
/// `minionMelee`'s and `minionShooter`'s 0x25C (FACT `FUN_14074eb30`, OBSERVED 2 of 2 phoenixes;
/// FACT `FUN_14074ed20`, the same brain component).
#[must_use]
pub fn minion_states_wire(brain: &str) -> u64 {
    brain_states(brain).map_or(wires::BEHAVIOUR, |(wire, _)| wire)
}

/// What a placed NPC creature of the brain class `brain` adds to its spawn over its prefab: the
/// behaviour host's f1, the component that runs the brain, and that component with the brain's
/// states (`BRAIN_STATES`), as the official server bore c1's outpost NPCs (OBSERVED: the
/// adventure giver and the pentapod `immobile`, f1 59 and 0x76; the merchant `wanderer`, f1 269
/// and 0x21A). The prefabs leave f1 at -1 (FACT), and an NPC store's begin reads the brain
/// through it without a check (FACT `FUN_1406fe2a0`, `FUN_14074d310`), so a merchant without it
/// ends the game at E. `None` for a class without a row (`scriptable`, whose states are a script
/// trvd does not hold).
#[must_use]
pub fn placed_npc_behaviour(brain: &str) -> Option<Vec<u8>> {
    let (wire, named) = brain_states(brain)?;
    let build = || -> Result<Vec<u8>, BuildError> {
        let mut host = Delta::new(wires::BEHAVIOUR_HOST)?;
        host.set(1, Val::Int((wire / 2) as i64))?;
        let mut run = UpdateBuilder::new();
        run.push_delta(&host).push_delta(&states(wire, named)?);
        Ok(run.bytes())
    };
    Some(build().expect(FORMS))
}

/// The brain's int 0x56 f10 of a minion's birth (OBSERVED −1 in every plant's; meaning UNKNOWN).
const MINION_BRAIN_F10: i64 = -1;

/// The rig's voxel scale f3 in a minion's birth: 1/12 exactly in every plant's (OBSERVED 12 of 12),
/// where the plants' prefabs hold 0.083333, so not copied from them.
const RIG_SCALE: f32 = 1.0 / 12.0;

/// The cap component, whose f5 is the entity's birth on the world clock (FACT `FUN_1406f4850`).
const CAP_COMPONENT: u64 = 0x162;

/// A minion's birth as its spawn's overrides carry it ([`minion_birth`];
/// `libretrv_world::ability_entities::MinionView`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinionBirth<'a> {
    /// Where it stands, 0x2E f0.
    pub position: [f32; 3],
    /// How it is thrown, 0x2E f1; 0 leaves it out.
    pub velocity: [f32; 3],
    /// Its facing, 0x2E f6 and 0x56 f26; `None` leaves both out.
    pub yaw: Option<f32>,
    /// Its slots' abilities from slot 0, each one's prefab and id, 0x16 f0.
    pub items: &'a [(&'a str, u64)],
    /// The prefab's count of slots.
    pub slots: u64,
    /// Its home block, 0x56 f15.
    pub home: [i32; 3],
    /// Its owner, 0x0C f0.
    pub owner: u64,
    /// Its team, 0x0C f1; `None` leaves it to its prefab's.
    pub team: Option<i64>,
    /// The entity it came from, 0x0C f2; `None` leaves it out.
    pub parent: Option<u64>,
    /// The stats it took from its owner, by index.
    pub stats: &'a [(u64, f32)],
    /// Its brain's class, whose states its component gets and whom 0xDE f1 names
    /// (`BRAIN_STATES`).
    pub brain: &'a str,
    /// Its birth on the world clock, 0x162 f5, for a prefab that holds a 0x162.
    pub born: Option<f64>,
    /// Its health, 0x02 f22, where its prefab leaves it to the birth.
    pub health: Option<f64>,
    /// The parts its owner's skin hangs on its skeleton, 0x50 f1 and 0x178 f1
    /// (`super::PlayerBuilder::creature_parts`).
    pub parts: &'a [Part],
    /// An armed one's part after them, 0x50 f1 alone (`super::PlayerBuilder::summoned_weapon`).
    pub weapon: Option<&'a Part>,
    /// Its prefab: a rig (0x50) it holds gets its scale, and a lure ([`Prefab::lures`]) takes a
    /// player's body group and mask (0x0A f12, f11).
    pub prefab: Option<&'a Prefab>,
    /// The tags its spawner added, 0xD4 f1 after 0x0C; empty leaves 0xD4 out.
    pub tags: &'a [String],
}

/// The override list of a minion's form-A `WORLD_SPAWN_ENTITY`, in the order of the official
/// plants' births (OBSERVED, 12 of 12 in the chloromancer golden): 0x2E {f0, f6},
/// 0x16's items, 0x56, 0x0C {f0, f1}, 0x0E f0, 0x50, 0xDE f1, 0x162 f5 and 0x76's states; a
/// walker's 0x2E f1 and 0x02 f22 too (OBSERVED 24 of 24), a dressed one its skin's parts (OBSERVED
/// 9 of 9), f2 of 0x0C where it came from (OBSERVED 122 of 122), a lure's 0x0A (OBSERVED, G's neon
/// ninja decoys) and its spawner's tags in 0xD4 f1 (OBSERVED 2 of 2).
#[must_use]
pub fn minion_birth(birth: &MinionBirth<'_>) -> Vec<u8> {
    build_minion_birth(birth).expect(FORMS)
}

fn build_minion_birth(birth: &MinionBirth<'_>) -> Result<Vec<u8>, BuildError> {
    let lure = birth.prefab.is_some_and(Prefab::lures);
    let rigged = birth
        .prefab
        .is_none_or(|prefab| prefab.has(super::look::RIG));
    let mut run = UpdateBuilder::new();
    let mut transform = Body::new(wires::TRANSFORM)?;
    transform.set(0, Val::Floats(birth.position.to_vec()))?;
    if birth.velocity != [0.0; 3] {
        transform.set(1, Val::Floats(birth.velocity.to_vec()))?;
    }
    if let Some(yaw) = birth.yaw {
        transform.set(6, Val::Floats(protocol::yaw_quaternion(yaw).to_vec()))?;
    }
    run.push(&transform);
    if !birth.items.is_empty() {
        let mut abilities = Delta::new(wires::ABILITY_SLOTS)?;
        for (at, &(path, id)) in birth.items.iter().enumerate() {
            abilities.set_index(0, birth.slots, at as u64, slot(path, id)?)?;
        }
        run.push_delta(&abilities);
    }
    let mut ai = Body::new(wires::AI)?;
    ai.set(10, Val::Int(MINION_BRAIN_F10))?
        .set(15, Val::Ints(birth.home.map(i64::from).to_vec()))?;
    if let Some(yaw) = birth.yaw {
        ai.set(26, Val::F32(yaw))?;
    }
    run.push(&ai);
    let mut team = Body::new(wires::TEAM)?;
    // The ids' eight bytes as they are.
    team.set(0, Val::I64(birth.owner as i64))?;
    if let Some(own) = birth.team {
        team.set(1, Val::I64(own))?;
    }
    if let Some(parent) = birth.parent {
        team.set(2, Val::I64(parent as i64))?;
    }
    run.push(&team);
    if !birth.tags.is_empty() {
        let mut tags = Body::new(wires::TAGS)?;
        tags.set(
            1,
            Val::List(birth.tags.iter().cloned().map(Val::Str).collect()),
        )?;
        run.push(&tags);
    }
    let mut stats = Delta::new(wires::STATS)?;
    for &(index, value) in birth.stats {
        stats.set_index(0, MOB_STATS, index, Val::F32(value))?;
    }
    run.push_delta(&stats);
    if let Some(health) = birth.health {
        let mut body = Body::new(wires::HEALTH)?;
        body.set(22, Val::F64(health))?;
        run.push(&body);
    }
    if lure {
        let player = libretrv_world::ability_entities::sweep::Body::PLAYER;
        let mut body = Body::new(wires::RIGID_BODY)?;
        body.set(11, Val::Int(player.mask))?
            .set(12, Val::Int(player.group))?;
        run.push(&body);
    }
    dressed(&mut run, birth.parts, birth.weapon, rigged)?;
    let (wire, named) = brain_states(birth.brain).unwrap_or((wires::BEHAVIOUR, &[]));
    let mut host = Body::new(wires::BEHAVIOUR_HOST)?;
    host.set(1, Val::Int((wire / 2) as i64))?;
    run.push(&host);
    if let Some(born) = birth.born {
        let mut cap = Body::new(CAP_COMPONENT)?;
        cap.set(5, Val::F64(born))?;
        run.push(&cap);
    }
    if !named.is_empty() {
        run.push_delta(&states(wire, named)?);
    }
    Ok(run.bytes())
}

/// The parts its owner's skin hangs on a creature, as a birth carries them: the rig 0x50 with
/// `parts` inserted from key 0, then 0x178 f1 for one dressed (FACT `FUN_14079f270` writes only the
/// rig).
fn dressed(
    run: &mut UpdateBuilder,
    parts: &[Part],
    weapon: Option<&Part>,
    rigged: bool,
) -> Result<(), BuildError> {
    if rigged {
        let mut rig = Delta::new(super::look::RIG)?;
        let carried: Vec<&Part> = parts.iter().chain(weapon).collect();
        for (key, part) in (0..).zip(&carried) {
            rig.insert_entry(1, key, part.inserted())?;
        }
        if !carried.is_empty() {
            rig.map_count(1, carried.len() as u64)?;
        }
        rig.set(3, Val::F32(RIG_SCALE))?;
        run.push_delta(&rig);
    }
    if !parts.is_empty() {
        let mut attached = Body::new(ATTACHMENTS)?;
        attached.set(1, Val::List(parts.iter().map(Part::inserted).collect()))?;
        run.push(&attached);
    }
    Ok(())
}

/// The parts `lost` of a minion its owner's skin dresses with `parts`, each one's piece the skin's
/// part at its attach point, and the pieces left once every part at `off` is off (FACT
/// `FUN_1407043a0`); `None` where the skin dresses nothing.
#[must_use]
pub fn dressed_pieces(
    lost: &[(usize, PartEntry)],
    parts: &[Part],
    off: &[String],
) -> Option<(Vec<(usize, PartEntry)>, usize)> {
    let at = |attach: &str| {
        let on = |(_, part): &(u64, &Part)| part.point.eq_ignore_ascii_case(attach);
        (0..).zip(parts).find(on)
    };
    let lost = lost.iter().map(|(index, entry)| {
        let piece = at(&entry.attach).map(|(key, part)| RigPiece {
            key,
            model: part.blueprint.clone(),
        });
        let entry = PartEntry {
            piece,
            ..entry.clone()
        };
        (*index, entry)
    });
    let erased = off.iter().filter(|attach| at(attach).is_some()).count();
    (!parts.is_empty()).then(|| (lost.collect(), parts.len() - erased))
}

/// The override list of an attached familiar's form-A `WORLD_SPAWN_ENTITY`
/// ([`libretrv_content::tables::FamiliarForm::Attached`]), the official's and nothing more (OBSERVED,
/// 5 of 5 of the Dracolyte's dragon).
#[must_use]
pub fn familiar_birth(position: [f32; 3], owner: u64, parts: &[Part]) -> Vec<u8> {
    build_familiar_birth(position, owner, parts).expect(FORMS)
}

fn build_familiar_birth(
    position: [f32; 3],
    owner: u64,
    parts: &[Part],
) -> Result<Vec<u8>, BuildError> {
    let mut run = UpdateBuilder::new();
    let mut transform = Delta::new(wires::TRANSFORM)?;
    transform.set(0, Val::Floats(position.to_vec()))?;
    run.push_delta(&transform);
    dressed(&mut run, parts, None, true)?;
    let mut team = Delta::new(wires::TEAM)?;
    team.set(0, Val::I64(i64::try_from(owner).unwrap_or(i64::MAX)))?
        .set(1, Val::I64(libretrv_world::PLAYER_TEAM))?;
    let mut tags = Delta::new(wires::TAGS)?;
    tags.set(1, Val::List(vec![Val::Str(protocol::ALLY_TAG.to_owned())]))?;
    run.push_delta(&team).push_delta(&tags);
    Ok(run.bytes())
}

/// A mob's prefab in the install: `prefabs/<prefab>.binfab` (OBSERVED for every asset path of
/// S1's spawns, docs/research/s7-mob-assets.md section 1.1).
fn prefab_path(mob: &Mob) -> String {
    format!("prefabs/{}.binfab", mob.prefab)
}

/// What an activation does with a mob's walking slow ([`build_activation`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Slow {
    /// It puts it on, at its factor: a mob's.
    On(f32),
    /// It takes it off: a mob's born fighting, whose birth's frame put it on.
    Off,
    /// It leaves it be: a plant's, which has none.
    Untouched,
}

/// A mob's activation (module docs), with `slow`, its state on the component `states`: its attack
/// state for one born `fighting`, else idle. An ally's is these parts without 0x76
/// (`protocol::ally_activation`), which must stay with them.
fn build_activation(
    slow: Slow,
    fighting: bool,
    states: u64,
    effects: Option<&Delta>,
) -> Result<Vec<u8>, BuildError> {
    let mut locomotion = Delta::new(wires::LOCOMOTION)?;
    // Never written by the client (flag 0x1); the official server sent it here and at every stop
    // of a mob, and the client reads it in a mob's updates (FACT, module docs).
    locomotion.set_observed(0, 0, Val::Int(STANDING))?;
    let mut ground = Body::new(wires::GROUND)?;
    ground.set(1, Val::Int(GROUND_F1))?;
    let mut behaviour = Delta::new(states)?;
    // As the locomotion state: the state's key, in every state change of a mob too.
    let state = if fighting { FIGHTING } else { IDLE };
    behaviour.set_observed(0, 0, Val::Int(state))?;
    let mut run = UpdateBuilder::new();
    run.push_delta(&locomotion).push(&ground);
    if let Some(effects) = effects {
        run.push_delta(effects);
    }
    // The `npcmovement` slow, f2 the factor (OBSERVED, s7-spawn-and-chat.md section 4.1): a
    // chase removes it and a give-up adds it again (`protocol::mob_state`).
    match slow {
        Slow::On(factor) => {
            run.push_delta(&protocol::walk_slow(Some(factor)));
        }
        Slow::Off => {
            run.push_delta(&protocol::walk_slow(None));
        }
        Slow::Untouched => {}
    }
    run.push_delta(&behaviour);
    Ok(run.bytes())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use libretrv_content::Install;
    use libretrv_content::binfab::{self, Value};
    use libretrv_content::tables::Behaviour;
    use libretrv_content::varint::{write_uleb, zigzag};
    use libretrv_entity::{Change, ComponentView, EntityBuilder, Patch, UpdateView};

    use super::*;
    use crate::reading;

    impl MobPrefab {
        /// [`MobPrefab::of`] the prefab `data`, read as the table reads it.
        fn read(path: &str, data: &[u8]) -> Result<Self, MobRefusal> {
            let unreadable = |why: String| MobRefusal::Unreadable {
                path: path.to_owned(),
                why,
            };
            binfab::parse_entity(data).map_err(|failure| unreadable(failure.to_string()))?;
            let prefab = Prefab::read(path, data).ok_or_else(|| unreadable(String::new()))?;
            MobPrefab::of(path, &prefab)
        }
    }

    fn mob(name: &str) -> MobId {
        Data::builtin().find(name).unwrap()
    }

    fn entry(name: &str) -> &'static Mob {
        Data::builtin().named(name).unwrap()
    }

    fn le(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn framed(wire: u64, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        write_uleb(wire, &mut out);
        write_uleb(body.len() as u64, &mut out);
        out.extend_from_slice(body);
        out
    }

    /// 0x0E f1, modifier 0 added: the `npcmovement` slow, as s7-spawn-and-chat.md section 4.1 and
    /// s8-mob-motion.md section 3.3 give it (an OBSERVED form already in the repository, not a
    /// golden).
    const SLOW_ON: [u8; 41] = [
        0xce, 0x01, 0xae, 0x01, 0x02, 0x00, 0x10, 0x10, 0x08, 0x24, 0x9a, 0x99, 0x99, 0x3e, 0x38,
        0x0b, b'n', b'p', b'c', b'm', b'o', b'v', b'e', b'm', b'e', b'n', b't', 0x46, 0xff, 0xff,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x50, 0x66, 0x1e, 0x08, 0x1e,
    ];

    /// The birth of s7-spawn-and-chat.md section 3.2, written out by hand from its table for a mob
    /// at `position` on `home`, facing `yaw`, its ability `ability`, tagged `tag`.
    fn documented_birth(
        ability: u64,
        position: [f32; 3],
        home: [i32; 3],
        yaw: f32,
        tag: &str,
    ) -> Vec<u8> {
        let transform = [&[0x0c, 0x34][..], &le(&position), &[0x1e]].concat();
        let mut pointer = vec![0x00, 0x20];
        pointer.extend_from_slice(b"abilities/npc/basic_attack_melee");
        write_uleb(zigzag(i64::try_from(ability).unwrap()), &mut pointer);
        pointer.extend_from_slice(&[0x62, 0x04, 0xe0, 0x02, 0x02, 0x1e]);
        let mut slots = vec![0x3e, 0xae, 0x10, 0x04, 0x5e];
        write_uleb(pointer.len() as u64, &mut slots);
        slots.extend(&pointer);
        slots.extend_from_slice(&[0x10, 0x02, 0x1e, 0x08, 0x1e]);
        let mut ai = vec![0xfc, 0x01, 0x30];
        for value in home {
            write_uleb(zigzag(i64::from(value)), &mut ai);
        }
        ai.extend_from_slice(&[0xa4, 0x03]);
        ai.extend(le(&[yaw]));
        ai.push(0x1e);
        let mut tags = vec![0xbe, 0x01, 0x18, 0x00, 0x04];
        write_uleb(tag.len() as u64, &mut tags);
        tags.extend_from_slice(tag.as_bytes());
        tags.extend_from_slice(&[0x08, 0x1e]);
        let mut stats = vec![0x3e, 0xf4, 0x05];
        for (index, value) in [
            (0u64, 6.0f32),
            (1, 6.0),
            (2, 1100.0),
            (6, 5.0),
            (8, 68.0),
            (12, 0.95),
            (18, 100.0),
            (27, 1.0),
        ] {
            write_uleb((index << 4) | 4, &mut stats);
            stats.extend(value.to_le_bytes());
        }
        stats.extend_from_slice(&[0x08, 0x1e]);
        let health = [&[0xe6, 0x02][..], &1100.0f64.to_le_bytes(), &[0x1e]].concat();
        let host = [0x10, 0x76, 0x1e];
        let mut states = vec![0x1e, 0x4e, 0xae, 0x04];
        for (key, name) in [
            (1u8, "idlewander"),
            (2, "meleeattack"),
            (3, "heal"),
            (6, "return"),
        ] {
            states.extend([(key << 4) | 2, 0x08, name.len() as u8]);
            states.extend(name.as_bytes());
            states.extend([0xae, 0x01, 0x1e, 0x1e]);
        }
        states.extend([0x08, 0x1e]);
        [
            framed(0x2e, &transform),
            framed(0x16, &slots),
            framed(0x56, &ai),
            framed(0xd4, &tags),
            framed(0x0e, &stats),
            framed(0x02, &health),
            framed(0xde, &host),
            framed(0x76, &states),
        ]
        .concat()
    }

    #[test]
    fn a_firefly_is_born_with_its_shot_its_attack_state_and_its_health() {
        use libretrv_entity::{Change, ComponentView};

        let catalog = MobCatalog::synthetic();
        let firefly = mob("firefly");
        let birth = catalog
            .birth(
                firefly,
                70_001,
                [66.5, 87.0, 3.5],
                [66, 87, 3],
                1.25,
                HUB_TAG,
            )
            .unwrap();
        let run = libretrv_entity::UpdateView::parse(&birth).unwrap();
        assert_eq!(run.wires().collect::<Vec<_>>(), BIRTH_COMPONENTS);
        // Its shot in slot 0, in place of the melee attack.
        let slots = run.component(wires::ABILITY_SLOTS).unwrap();
        let [(0, Change::Update(Val::Obj(slot)))] = &slots.patch(0, 0).unwrap().entries[..] else {
            panic!("one slot");
        };
        assert!(matches!(
            slot.get(0, 0),
            Some(Val::Prefab { path, id: 70_001, .. }) if path == "abilities/npc/firefly_shoot"
        ));
        // Its health, level 0's (a plain birth carries no prefab's factor), and its MaxHealth with
        // it.
        let health = run.component(wires::HEALTH).unwrap();
        assert_eq!(health.field(22), Some(Val::F64(1100.0)));
        let stats =
            ComponentView::parse_delta(wires::STATS, run.component(wires::STATS).unwrap().body())
                .unwrap();
        let entries = stats.patch(0, 0).unwrap().entries;
        assert!(entries.contains(&(MAX_HEALTH_STAT, Change::Update(Val::F32(1100.0)))));
        assert_eq!(entries.len(), Data::builtin().birth_stats().len() + 1);
        // Its attack state, shootattack, at key 2.
        let behaviour = run.component(wires::BEHAVIOUR).unwrap();
        let states = behaviour.patch(1, 0).unwrap().entries;
        let names: Vec<(u64, Option<Val>)> = states
            .iter()
            .map(|(key, change)| match change {
                Change::Replace(Val::Obj(state)) | Change::Update(Val::Obj(state)) => {
                    (*key, state.get(0, 0).cloned())
                }
                _ => (*key, None),
            })
            .collect();
        assert_eq!(names[1], (2, Some(Val::Str("shootattack".into()))));
    }

    #[test]
    fn a_shooting_minion_is_born_on_the_minion_brain_with_its_shot_and_its_follow() {
        // The Tomb Raiser's pet3: without its row it would be born on 0x76 with no states.
        assert_eq!(minion_states_wire("minionShooter"), wires::MINION_BEHAVIOUR);
        let birth = minion_birth(&MinionBirth {
            position: [1.5, 33.5, 2.25],
            velocity: [0.0; 3],
            yaw: None,
            items: &[],
            slots: 16,
            home: [1, 32, 2],
            owner: 41,
            team: None,
            parent: None,
            stats: &[],
            brain: "minionShooter",
            born: None,
            health: None,
            parts: &[],
            weapon: None,
            prefab: None,
            tags: &[],
        });
        let run = UpdateView::parse(&birth).unwrap();
        let states = run
            .component(wires::MINION_BEHAVIOUR)
            .unwrap()
            .patch(1, 0)
            .unwrap()
            .entries;
        let named: Vec<(u64, Option<Val>)> = states
            .iter()
            .map(|(key, change)| match change {
                Change::Replace(Val::Obj(state)) => (*key, state.get(0, 0).cloned()),
                other => panic!("a fresh entry: {other:?}"),
            })
            .collect();
        assert!(named.contains(&(2, Some(Val::Str("shootattack".into())))));
        assert!(named.contains(&(5, Some(Val::Str("follow".into())))));
    }

    /// A roster mob's birth in a tiered world tells its zone level in 0x56 f10, a merchant's and a
    /// Novice one's none, the prefab's 0 (OBSERVED: aw and na, every tiered world's npc births).
    #[test]
    fn a_roster_mobs_birth_carries_its_zone_level_in_f10() {
        use libretrv_world::mobs::MobRole;
        let data = Arc::clone(Data::builtin());
        let mob = data.find("fae").unwrap();
        let f10 = |level: u8, prefab: Option<&Prefab>| {
            let seed =
                libretrv_world::MobSeed::of_tier("fae", &data, level, MobRole::Normal, prefab);
            let plain = plain_view(&data, mob, 900_001, [0.5, 85.0, 0.5], [0, 85, 0], 0.0);
            let view = MobView {
                level: seed.level,
                ..plain
            };
            let birth = MobPrefab::OBSERVED.birth(&data, mob, &view, "highlands");
            let run = UpdateView::parse(&birth).unwrap();
            run.component(wires::AI).unwrap().field(10)
        };
        for level in [4, 9, 13] {
            assert_eq!(f10(level, None), Some(Val::Int(level.into())));
        }
        assert_eq!(f10(0, None), None);
        let merchant = Prefab {
            path: "npc/hub/merchant_zq".into(),
            ..Prefab::default()
        };
        assert_eq!(f10(9, Some(&merchant)), None);
    }

    /// An affixed Radiant Giant is drawn 1.5 times its prefab's 0.82 with its box 1.5 times its
    /// prefab's (OBSERVED, 23 of 51 giants).
    #[test]
    fn an_affixed_birth_is_drawn_larger_with_its_box() {
        let data = Arc::clone(Data::builtin());
        let mob = data.find("radiant_giant").unwrap();
        let prefab = MobPrefab {
            scale: 0.82,
            bounds: Some([0.5, 1.5, 0.5]),
            ..MobPrefab::OBSERVED
        };
        let plain = plain_view(&data, mob, 900_001, [0.5, 85.0, 0.5], [0, 85, 0], 0.0);
        let view = MobView {
            scale: 1.5,
            ..plain
        };
        let birth = prefab.birth(&data, mob, &view, HUB_TAG);
        let run = UpdateView::parse(&birth).unwrap();
        let scale = run.component(wires::TRANSFORM).unwrap().field(4);
        assert_eq!(scale, Some(Val::F32(0.82 * 1.5)));
        let size = run.component(BOX).unwrap().field(0);
        assert_eq!(size, Some(Val::Floats(vec![0.75, 2.25, 0.75])));
        let plain = prefab.birth(&data, mob, &MobView { scale: 1.0, ..view }, HUB_TAG);
        let plain = UpdateView::parse(&plain).unwrap();
        assert!(plain.component(BOX).is_none());
    }

    /// A boss's mods ride in its spawn: 0x102 f0 after its tags, one entry under each effect id,
    /// the affix prefab with its trigger component, its look and its side, byte for byte as the
    /// DW form-A births held them but for the ids and the clock (gap-1-9 §4: a periodic mod's, the
    /// gravity well's 0x108 with its s2 f1, and a tank's two pulses).
    #[test]
    fn an_affixed_birth_carries_its_mods_entries_in_its_spawn() {
        use libretrv_world::mobs::affixes::AffixEntry;
        let data = Data::builtin();
        let mods = data.mob_tiers().mods();
        let row = |name: &str| &mods.iter().find(|row| row.name == name).unwrap().entries;
        let born = std::time::Instant::now();
        let mut view = plain_view(
            data,
            mob("spider"),
            627_520,
            [0.5, 23.0, 0.5],
            [0, 23, 0],
            0.0,
        );
        view.entity = libretrv_world::EntityId(627_519);
        let entries = (row("mushroom_master").iter())
            .chain(row("gravity_well"))
            .chain(row("tank"));
        view.affixes = (entries.zip(627_523..))
            .map(|(entry, effect)| AffixEntry {
                effect: libretrv_world::EntityId(effect),
                entry: entry.clone(),
                start: born,
            })
            .collect();
        let clock = |at| if at == born { 484.892_143 } else { -1.0 };
        let birth = MobCatalog::synthetic()
            .birth_at(mob("spider"), &view, HUB_TAG, &clock)
            .unwrap();
        let run = UpdateView::parse(&birth).unwrap();
        let wires: Vec<u64> = run.wires().collect();
        assert_eq!(wires[3..6], [wires::TAGS, EFFECTS, wires::STATS]);
        let patch = run.component(EFFECTS).unwrap().patch(0, 0).unwrap();
        assert_eq!(patch.count, 4);
        let keys: Vec<u64> = patch.entries.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys, [627_523, 627_524, 627_525, 627_526]);
        // The trigger component: s0 the boss, 33 and the start; then s1, and s2 the gravity
        // well's f1.
        let i64s = |tag: u8, value: i64| [&[tag][..], &value.to_le_bytes()].concat();
        let start = [&[0x56][..], &484.892_143f64.to_le_bytes()].concat();
        let s0 = [i64s(0x06, 627_519), i64s(0x16, 33), start].concat();
        let ends = |n: usize| vec![0x1e; n];
        let look = |particle: &str, at: &str| {
            let text =
                |tag: u8, text: &str| [&[tag, text.len() as u8][..], text.as_bytes()].concat();
            [text(0x08, particle), text(0x18, at), vec![0x30, 0x00, 0x1e]].concat()
        };
        let side = [i64s(0x16, 2), ends(1)].concat();
        let well = 0.066_667f64.to_le_bytes().to_vec();
        let expected = [
            (
                0x13c,
                [s0.clone(), ends(3)].concat(),
                look(
                    "particles/character_npc_affix_mushrooms_ambient_01.pkfx",
                    "vfx_top",
                ),
            ),
            (
                0x108,
                [s0.clone(), ends(2), vec![0x16], well, ends(1)].concat(),
                look(
                    "particles/character_npc_affix_gravityWell_01.pkfx",
                    "vfx_ground",
                ),
            ),
            (
                0x13a,
                [s0.clone(), ends(3)].concat(),
                [
                    &[0x08, 5][..],
                    b"pulse",
                    &[0x24, 0x00, 0xfa, 0x41, 0x2d, 0x1e],
                ]
                .concat(),
            ),
            (
                0x13a,
                [s0.clone(), ends(3)].concat(),
                [
                    &[0x08, 5][..],
                    b"pulse",
                    &[0x24, 0x00, 0x0a, 0x00, 0xfa, 0x1e],
                ]
                .concat(),
            ),
        ];
        for ((key, change), (comp, trigger, look)) in patch.entries.iter().zip(expected) {
            let Change::Replace(Val::Obj(entry)) = change else {
                panic!("{key}: {change:?}");
            };
            let Some(Val::Prefab {
                path,
                id,
                overrides,
            }) = entry.get(0, 0)
            else {
                panic!("{key}: {entry:?}");
            };
            assert_eq!((path.as_str(), *id as u64), (AFFIX_PREFAB, *key));
            let want = [
                (comp, trigger),
                (AFFIX_LOOK, look),
                (wires::TEAM, side.clone()),
            ];
            assert_eq!(overrides, &want, "{key}");
        }
        // A birth of no mod carries no 0x102.
        view.affixes.clear();
        let plain = MobCatalog::synthetic().birth_at(mob("spider"), &view, HUB_TAG, &clock);
        assert!(
            UpdateView::parse(&plain.unwrap())
                .unwrap()
                .component(EFFECTS)
                .is_none()
        );
    }

    #[test]
    fn a_birth_is_the_observed_override_list() {
        let catalog = MobCatalog::synthetic();
        // A block centre at a whole height, as the births stood; an ability id and a home of the
        // template's varint widths (3 bytes; 2, 2 and 1): 241 bytes, as the template.
        let (position, home, yaw) = ([66.5, 87.0, 3.5], [66, 87, 3], 1.25);
        let birth = catalog
            .birth(mob("fae"), 70_001, position, home, yaw, HUB_TAG)
            .unwrap();
        assert_eq!(
            birth,
            documented_birth(70_001, position, home, yaw, HUB_TAG)
        );
        assert_eq!(birth.len(), 241);
        // Every mob is born alike, its asset path aside, which travels in field 2.
        for name in ["spider", "tortoise", "trex"] {
            assert_eq!(
                catalog.birth(mob(name), 70_001, position, home, yaw, HUB_TAG),
                Ok(birth.clone())
            );
        }
        // Other ids, places and tags: the varints grow, the forms stay.
        let far = catalog
            .birth(
                mob("spider"),
                1 << 40,
                [-1000.5, 3.0, 20_000.5],
                [-1001, 3, 20_000],
                -0.5,
                "highlands",
            )
            .unwrap();
        assert_eq!(
            far,
            documented_birth(
                1 << 40,
                [-1000.5, 3.0, 20_000.5],
                [-1001, 3, 20_000],
                -0.5,
                "highlands"
            )
        );

        // Read back against the schema: the eight components in order, nothing unexpected, and
        // the values of the module docs.
        let view = UpdateView::parse(&birth).unwrap();
        assert_eq!(view.wires().collect::<Vec<_>>(), BIRTH_COMPONENTS);
        for component in view.components() {
            assert_eq!(component.notes(), [], "{:#x}", component.wire());
        }
        let component = |wire| view.component(wire).unwrap();
        assert_eq!(
            component(wires::TRANSFORM).fields(0),
            [0],
            "the position alone"
        );
        assert_eq!(
            component(wires::TRANSFORM).get(0, 0),
            Some(Val::Floats(position.to_vec()))
        );
        let Some(Patch {
            count: 16,
            entries,
            removed,
        }) = component(wires::ABILITY_SLOTS).patch(0, 0)
        else {
            panic!("a delta of the 16 slots");
        };
        assert!(removed.is_empty());
        let [(0, Change::Update(Val::Obj(slot)))] = &entries[..] else {
            panic!("slot 0 alone: {entries:?}");
        };
        let Some(Val::Prefab {
            path,
            id,
            overrides,
        }) = slot.get(0, 0)
        else {
            panic!("an ability built from its prefab");
        };
        assert_eq!(
            (path.as_str(), *id),
            (entry("fae").ability.as_str(), 70_001)
        );
        assert_eq!(overrides, &[(0x62, vec![0xe0, 0x02, 0x02, 0x1e])]);
        assert_eq!(slot.get(0, 1), Some(&Val::Int(1)));
        let ai = component(wires::AI);
        assert_eq!(ai.fields(0), [15, 26], "no name, no attacks: the prefab's");
        assert_eq!(ai.get(0, 15), Some(Val::Ints(vec![66, 87, 3])));
        assert_eq!(ai.get(0, 26), Some(Val::F32(1.25)));
        assert_eq!(
            component(wires::TAGS).get(0, 1),
            Some(Val::List(vec![Val::Str(HUB_TAG.to_owned())]))
        );
        let stats = component(wires::STATS).patch(0, 0).unwrap();
        assert_eq!(stats.count, 47);
        let indices: Vec<u64> = stats.entries.iter().map(|(index, _)| *index).collect();
        assert_eq!(indices, [0, 1, 2, 6, 8, 12, 18, 27]);
        assert_eq!(stats.entries[2].1, Change::Update(Val::F32(1100.0)));
        assert_eq!(
            component(wires::HEALTH).get(0, 22),
            Some(Val::F64(plain_health(Data::builtin())))
        );
        assert_eq!(
            component(wires::BEHAVIOUR_HOST).get(0, 1),
            Some(Val::Int(59))
        );
        let behaviour = component(wires::BEHAVIOUR);
        assert!(
            behaviour.fields(0).is_empty(),
            "section 0 as the client has it"
        );
        let states = behaviour.patch(1, 0).unwrap();
        assert_eq!(states.count, 4);
        let named: Vec<(u64, Option<Val>)> = states
            .entries
            .iter()
            .map(|(key, change)| match change {
                Change::Replace(Val::Obj(state)) => (*key, state.get(0, 0).cloned()),
                other => panic!("a fresh entry: {other:?}"),
            })
            .collect();
        assert_eq!(
            named,
            [
                (1, Some(Val::Str("idlewander".into()))),
                (2, Some(Val::Str("meleeattack".into()))),
                (3, Some(Val::Str("heal".into()))),
                (6, Some(Val::Str("return".into())))
            ]
        );
    }

    #[test]
    fn the_activation_is_the_observed_update() {
        // s7-spawn-and-chat.md section 4.1: 60 bytes, no id inside.
        let expected = [
            &[0x58, 0x04, 0x00, 0x10, 0x1e, 0x1e][..],
            &[0x26, 0x03, 0x10, 0x00, 0x1e],
            &[0x0e, 0x29],
            &SLOW_ON,
            &[0x76, 0x04, 0x00, 0x02, 0x1e, 0x1e],
        ]
        .concat();
        let activation = MobCatalog::activation(Data::builtin());
        assert_eq!(activation, expected);
        assert_eq!(activation.len(), 60);
        let view = UpdateView::parse(&activation).unwrap();
        assert_eq!(view.wires().collect::<Vec<_>>(), ACTIVATION_COMPONENTS);
        assert_eq!(
            view.component(wires::LOCOMOTION).unwrap().get(0, 0),
            Some(Val::Int(8))
        );
        assert_eq!(
            view.component(wires::BEHAVIOUR).unwrap().get(0, 0),
            Some(Val::Int(1))
        );
        assert_eq!(
            view.component(wires::GROUND).unwrap().get(0, 1),
            Some(Val::Int(0))
        );
        // The message trvd's test clients read as an activation.
        let message = protocol::object_activation(70_000, activation);
        assert_eq!(
            reading::parse_object_activation(&message),
            Some((70_000, 60))
        );
        // A Pinnacle's Titan born fighting: its birth's frame tells its search and target, the
        // slow on and its attack state; its activation takes the slow off and keeps that state.
        let awoke = protocol::mob_awoke(70_000, Some(38.89), Some(4242), 0.3);
        let awoke = UpdateView::parse(awoke.field(1).unwrap().value.as_bytes().unwrap()).unwrap();
        let ai = awoke.component(wires::AI).unwrap();
        let told = (ai.field(6), ai.field(8), ai.field(18));
        let wanted = (Val::F32(38.89), Val::I64(4242), Val::Bool(true));
        assert_eq!(told, (Some(wanted.0), Some(wanted.1), Some(wanted.2)));
        let fighting = MobCatalog::fighting_activation();
        for update in [awoke, UpdateView::parse(&fighting).unwrap()] {
            let state = update.component(wires::BEHAVIOUR).unwrap().get(0, 0);
            assert_eq!(state, Some(Val::Int(2)));
        }
        let message = protocol::object_activation(70_000, fighting);
        assert!(reading::parse_object_activation(&message).is_some());
    }

    /// A made-up mob prefab of the shape of the roster's prefabs (s7-mob-assets.md section 5.4):
    /// kind `kind`, the components the birth writes over and the mobs' team but `without`,
    /// `slots` empty slots and `stats` stats.
    fn prefab(kind: u8, without: Option<u64>, slots: usize, stats: usize) -> Vec<u8> {
        prefab_of(kind, without, slots, stats, protocol::MOB_TEAM)
    }

    /// [`prefab`] of the team `team`, its 0x0C f1.
    fn prefab_of(kind: u8, without: Option<u64>, slots: usize, stats: usize, team: i64) -> Vec<u8> {
        let mut entity = EntityBuilder::new(kind, 0);
        let mut body = |wire: u64, fields: Vec<(u64, Val)>| {
            if Some(wire) == without {
                return;
            }
            let mut component = Body::new(wire).unwrap();
            for (num, value) in fields {
                component.set(num, value).unwrap();
            }
            entity.push(&component);
        };
        body(0x2e, vec![(3, Val::F32(-29.0))]);
        let slot = Val::Obj(Obj::new().with(0, Val::Null).with(1, Val::Int(0)));
        body(0x16, vec![(0, Val::List(vec![slot; slots]))]);
        body(0x56, vec![(4, Val::Str("$zq_made_up_name".into()))]);
        body(0xd4, vec![(0, Val::List(vec![Val::Str("zqdrop".into())]))]);
        body(0x0e, vec![(0, Val::List(vec![Val::F32(0.0); stats]))]);
        body(0x02, vec![(22, Val::F64(-1.0))]);
        body(0xde, vec![(1, Val::Int(1))]);
        body(0x0c, vec![(1, Val::I64(team))]);
        entity.assemble()
    }

    #[test]
    fn a_mob_whose_prefab_team_is_not_the_mobs_is_born_on_the_mobs_team() {
        let path = "prefabs/npc/zq_made_up.binfab";
        let born = |data: Vec<u8>, team: i64| {
            let prefab = MobPrefab::read(path, &data).unwrap();
            assert_eq!(prefab.team, team);
            let (data, hoppet) = (Data::builtin(), mob("hoppet"));
            let view = plain_view(data, hoppet, 70_001, [66.5, 87.0, 3.5], [66, 87, 3], 1.25);
            prefab.birth(data, hoppet, &view, HUB_TAG)
        };
        let team_of = |birth: &[u8]| {
            let view = UpdateView::parse(birth).unwrap();
            let team = view.component(wires::TEAM)?;
            assert_eq!(team.fields(0), [1], "f1 alone");
            team.field(1)
        };
        // Of the mobs' team: the eight OBSERVED components alone.
        let hostile = born(prefab(0x58, None, 16, 47), protocol::MOB_TEAM);
        assert_eq!(
            UpdateView::parse(&hostile)
                .unwrap()
                .wires()
                .collect::<Vec<_>>(),
            BIRTH_COMPONENTS
        );
        // Of the players' team, as the two greybox prefabs are: the same eight, then 0x0C.
        let friendly = born(prefab_of(0x58, None, 16, 47, 1), 1);
        let components: Vec<u64> = UpdateView::parse(&friendly).unwrap().wires().collect();
        assert_eq!(components, [&BIRTH_COMPONENTS[..], &[wires::TEAM]].concat());
        assert!(friendly.starts_with(&hostile));
        assert_eq!(team_of(&friendly), Some(Val::I64(protocol::MOB_TEAM)));
        // A prefab without a team holds the client's default, 0, and is given the mobs' too.
        let none = born(prefab(0x58, Some(0x0c), 16, 47), 0);
        assert_eq!(team_of(&none), Some(Val::I64(protocol::MOB_TEAM)));
        assert_eq!(team_of(&hostile), None);
    }

    #[test]
    fn prefabs_of_another_shape_are_refused() {
        let path = "prefabs/npc/zq_made_up.binfab";
        assert_eq!(
            MobPrefab::read(path, &prefab(0x58, None, 16, 47)),
            Ok(MobPrefab::OBSERVED)
        );
        let refused = |data: Vec<u8>| MobPrefab::read(path, &data).unwrap_err();
        assert_eq!(
            refused(prefab(0x4e, None, 16, 47)),
            MobRefusal::NotACreature {
                path: path.into(),
                kind: 0x4e
            }
        );
        for wire in [0x2e, 0x16, 0x56, 0xd4, 0x0e, 0x02, 0xde] {
            assert_eq!(
                refused(prefab(0x58, Some(wire), 16, 47)),
                MobRefusal::NoComponent {
                    path: path.into(),
                    wire
                }
            );
        }
        assert_eq!(
            refused(prefab(0x58, None, 15, 47)),
            MobRefusal::Count {
                path: path.into(),
                wire: 0x16,
                found: 15,
                expected: 16
            }
        );
        assert_eq!(
            refused(prefab(0x58, None, 16, 48)),
            MobRefusal::Count {
                path: path.into(),
                wire: 0x0e,
                found: 48,
                expected: 47
            }
        );
        let mut cut = prefab(0x58, None, 16, 47);
        cut.pop();
        assert!(matches!(refused(cut), MobRefusal::Unreadable { .. }));
        // The texts follow "<name> cannot be spawned: ".
        assert_eq!(
            refused(prefab(0x58, Some(0x56), 16, 47)).to_string(),
            "its prefab prefabs/npc/zq_made_up.binfab has no component 0x56, which the birth \
             writes over"
        );
        assert_eq!(
            refused(prefab(0x36, None, 16, 47)).to_string(),
            "its prefab prefabs/npc/zq_made_up.binfab is an entity of kind 0x36, not a creature \
             (0x58)"
        );
    }

    #[test]
    fn a_catalog_keeps_or_refuses_each_mob() {
        // The synthetic catalog: every mob of the table, with the observed counts.
        let catalog = MobCatalog::synthetic();
        let names: Vec<&str> = catalog.spawnable().map(|mob| mob.name.as_str()).collect();
        let table: Vec<&str> = Data::builtin()
            .roster()
            .map(|(_, mob)| mob.name.as_str())
            .collect();
        assert_eq!(names, table);
        assert_eq!(catalog.refused().count(), 0);
        assert_eq!(catalog.prefab(mob("hoppet")), Ok(MobPrefab::OBSERVED));

        // A table without the prefabs refuses every mob, by its prefab's path.
        let catalog = MobCatalog::of(&Prefabs::default(), Data::builtin());
        assert_eq!(catalog.spawnable().count(), 0);
        let refused: Vec<(&str, MobRefusal)> = catalog
            .refused()
            .map(|(mob, refusal)| (mob.name.as_str(), refusal.clone()))
            .collect();
        assert_eq!(refused.len(), Data::builtin().roster().count());
        assert_eq!(
            refused[0],
            (
                "fae",
                MobRefusal::Missing {
                    path: "prefabs/npc/fae_shadow_mwarrior.binfab".into()
                }
            )
        );
        assert_eq!(
            refused[0].1.to_string(),
            "its prefab prefabs/npc/fae_shadow_mwarrior.binfab is not in the install"
        );
        assert!(matches!(
            catalog.birth(mob("spider"), 2, [0.5; 3], [0; 3], 0.0, HUB_TAG),
            Err(MobRefusal::Missing { .. })
        ));
    }

    /// A delve NPC, an `immobile` brain on the players' side, is born as Pell was: its brain's
    /// `idleimmobile` and `emote` and no 0x0C; a turret with its own two states, a spitsFire one
    /// owned and on the mobs' team (OBSERVED delves capture: Pell's 9 of 9 births, the turrets'
    /// 100 of 100). Both are activated and told their states with no walking slow (OBSERVED: 0x58,
    /// 0x26 and 0x76 in 118 of 118 turrets' activations, no `npcmovement` in their 1,621 updates).
    /// With `TRV_INSTALL`, the install's Pell and turrets are born so too.
    #[test]
    fn a_delve_npc_and_a_turret_are_born_and_told_as_their_brains_stand() {
        let data = Data::builtin();
        let made_up = |class: &str, team: i64| Prefab {
            path: format!("npc/delve/zq_{class}_{team}"),
            kind: CREATURE_KIND,
            components: [&BIRTH_COMPONENTS[..7], &[wires::TEAM]].concat(),
            slots: Some(16),
            stats: Some(vec![0.0; 47]),
            team: Some(team),
            behaviour: Some(Behaviour {
                class: class.into(),
                ..Behaviour::DEFAULT
            }),
            ..Prefab::default()
        };
        let view_of = |prefab: &Prefab, team: i64, owner: Option<u64>| {
            let mut view = plain_view(data, mob("fae"), 70_001, [6.5, 30.0, 3.5], [6, 30, 3], 0.5);
            (view.team, view.stance) = (team, Stance::of(prefab.behaviour.as_ref()));
            view.owner = owner.map(libretrv_world::EntityId);
            view
        };
        // Its components, its 0x0C's fields and its states' names by key.
        type Born = (Vec<u64>, Option<Vec<(u64, Val)>>, Vec<(u64, String)>);
        let born = |prefab: &Prefab, view: &MobView| -> Born {
            let birth = delve_birth(data, prefab, view).unwrap();
            let run = UpdateView::parse(&birth).unwrap();
            let team = run.component(wires::TEAM).map(|team| {
                let fields = team.fields(0);
                fields
                    .iter()
                    .map(|&f| (f, team.field(f).unwrap()))
                    .collect()
            });
            let states = run
                .component(wires::BEHAVIOUR)
                .unwrap()
                .patch(1, 0)
                .unwrap()
                .entries;
            let names = states.iter().filter_map(|(key, change)| match change {
                Change::Replace(Val::Obj(state)) | Change::Update(Val::Obj(state)) => {
                    match state.get(0, 0) {
                        Some(Val::Str(name)) => Some((*key, name.clone())),
                        _ => None,
                    }
                }
                _ => None,
            });
            (run.wires().collect(), team, names.collect())
        };
        let named = |states: &[(u64, &str)]| -> Vec<(u64, String)> {
            states
                .iter()
                .map(|&(key, name)| (key, name.to_owned()))
                .collect()
        };
        let npc_states = named(&[(1, "idleimmobile"), (8, "emote")]);
        let turret_states = named(&[(1, "idleimmobilehostile"), (2, "shootattackimmobile")]);
        // Pell's components, in its births' order (OBSERVED 9 of 9).
        let pell_wires = [0x2e, 0x16, 0x56, 0xd4, 0x0e, 0x02, 0xde, 0x76];
        let check = |npc: &Prefab, owned: &Prefab, path: &Prefab| {
            let (wires, team, states) = born(npc, &view_of(npc, 1, None));
            assert_eq!(
                (&wires[..], team, &states),
                (&pell_wires[..], None, &npc_states)
            );
            assert_eq!(delve_state_count(npc, Stance::Immobile), 2);
            let (wires, team, states) = born(owned, &view_of(owned, 2, Some(70_100)));
            let owner = Val::I64(70_100);
            let sided = vec![(0, owner.clone()), (1, Val::I64(2)), (2, owner)];
            assert_eq!(wires.last(), Some(&wires::TEAM));
            assert_eq!((team, &states), (Some(sided), &turret_states));
            let (wires, team, states) = born(path, &view_of(path, 2, None));
            assert_eq!(
                (&wires[..], team, &states),
                (&pell_wires[..], None, &turret_states)
            );
            let counts = [owned, path].map(|turret| delve_state_count(turret, Stance::Turret));
            assert_eq!(counts, [2, 2]);
        };
        let (npc, owned, path) = (
            made_up("immobile", 1),
            made_up("turret", 0),
            made_up("turret", 2),
        );
        check(&npc, &owned, &path);
        // A walking brain on the players' side keeps the old rule: the mobs' team over its own.
        let walker = made_up("meleeBasic", 1);
        let (_, team, _) = born(&walker, &view_of(&walker, 2, None));
        assert_eq!(team, Some(vec![(1, Val::I64(2))]));

        // Activated and told with no walking slow; a mob that walks keeps its own.
        let parts = |update: &[u8]| {
            UpdateView::parse(update)
                .unwrap()
                .wires()
                .collect::<Vec<_>>()
        };
        let standing = MobCatalog::standing_activation(false, None);
        assert_eq!(parts(&standing), [0x58, 0x26, 0x76]);
        let state = UpdateView::parse(&standing).unwrap();
        assert_eq!(
            state.component(wires::BEHAVIOUR).unwrap().get(0, 0),
            Some(Val::Int(1))
        );
        assert_eq!(parts(&MobCatalog::activation(data)), ACTIVATION_COMPONENTS);
        let told = |message: libretrv_codec::RawMessage| {
            parts(message.field(1).unwrap().value.as_bytes().unwrap())
        };
        let chase = protocol::MobState::Chase { target: 4242 };
        assert_eq!(
            told(protocol::standing_state(70_001, 2, chase)),
            [0x56, 0x76]
        );
        assert_eq!(
            told(protocol::mob_state_on(70_001, wires::BEHAVIOUR, 4, chase)),
            [0x56, 0x0e, 0x76]
        );
        let idle = protocol::standing_state(70_001, 2, protocol::MobState::Idle);
        let idle = UpdateView::parse(idle.field(1).unwrap().value.as_bytes().unwrap()).unwrap();
        let ai = idle.component(wires::AI).unwrap();
        assert_eq!(
            (ai.field(8), ai.field(18)),
            (Some(Val::I64(0)), Some(Val::Bool(false)))
        );

        // The install's: Pell, the spitsFire turret and a path blastflower.
        let Some(install) = install() else { return };
        let read = |key: &str| {
            let bytes = install.read(&format!("prefabs/{key}.binfab")).unwrap();
            Prefab::read(key, &bytes).unwrap()
        };
        let pell = read("npc/delve/discovery_caverns");
        assert_eq!(
            (pell.team, Stance::of(pell.behaviour.as_ref())),
            (Some(1), Stance::Immobile)
        );
        let spits = read("abilities/delve/mutators/spawnturret_onaggro_npc_turret");
        let flower = read("npc/delve/path/blastflower_greencave");
        check(&pell, &spits, &flower);
    }

    /// The install `TRV_INSTALL` names (a 103-457 one), if it is set and there.
    fn install() -> Option<Install> {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            eprintln!("TRV_INSTALL is not set: skipped");
            return None;
        };
        let root = PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            eprintln!("no TRV install at {}: skipped", root.display());
            return None;
        }
        Some(Install::open(root).expect("the install opens"))
    }

    /// The catalog of the install's world content, and that content.
    fn catalog(install: &Install) -> (MobCatalog, libretrv_world::WorldContent) {
        let content = libretrv_world::WorldContent::from_install(install, "en").unwrap();
        (MobCatalog::of(&content.prefabs, &content.data), content)
    }

    #[test]
    fn the_install_holds_a_prefab_for_every_mob() {
        use libretrv_content::tables::Behaviour;
        use libretrv_world::mobs::{MOB_BOUNDS, MOB_GRAVITY, firefly_bullet, firefly_shooter};
        use libretrv_world::{MobAttack, Ranged, ShooterBasic};
        let Some(install) = install() else { return };
        let (catalog, content) = catalog(&install);
        let refused: Vec<String> = catalog
            .refused()
            .map(|(mob, refusal)| format!("{}: {refusal}", mob.name))
            .collect();
        assert!(refused.is_empty(), "{refused:?}");
        // A roster birth's stance (`Stance::roster`): the turrets stand; no `immobile` brain does,
        // the greybox hoppet's included, as a roster birth is told the mob states.
        let hoppet = content.prefabs.get("npc/hoppet_greybox").unwrap();
        assert_eq!(Stance::of(hoppet.behaviour.as_ref()), Stance::Immobile);
        let standing: Vec<(&str, Stance)> = (content.mob_kinds.iter())
            .filter(|(_, kind)| !kind.stance.walks())
            .map(|(&id, kind)| (content.data.mob(id).name.as_str(), kind.stance))
            .collect();
        let pods =
            ["", "_a", "_b", "_c", "_d", "_e", "_f", "_g", "_h"].map(|s| format!("bobble_pod{s}"));
        let turrets =
            ["blastflower_ashen", "lobber_radiant_airmine", "moon_pistol"].map(String::from);
        let turrets: Vec<(&str, Stance)> = (turrets.iter().chain(&pods))
            .map(|name| (name.as_str(), Stance::Turret))
            .collect();
        assert_eq!(standing, turrets);
        // The tower's Titans, and the mobs their chains bear.
        let titans = libretrv_world::tower::TowerData::builtin().floors.iter();
        let titans: Vec<&str> = titans.map(|floor| floor.titan.as_str()).collect();
        let minions = content.prefabs.reach_mob(titans.iter().copied()).borne;
        let titans: Vec<&str> = (titans.into_iter())
            .chain(minions.iter().map(|minion| minion.path.as_str()))
            .collect();
        // What docs/research/s7-mob-assets.md section 5.4 found in the seven prefabs: 16 empty
        // slots {f0 a null pointer, f1 an int}, 47 floats, a name and an attack list, and no state
        // machine. Counts only.
        let mut own = Vec::new();
        for (id, mob) in Data::builtin().roster() {
            // Its ability sequences (`boss_tests`), its team
            // (`every_mob_of_the_table_is_born_on_the_mobs_team`), its brain and its size aside.
            assert_eq!(
                catalog.prefab(id).map(|prefab| MobPrefab {
                    abilities: Vec::new(),
                    team: protocol::MOB_TEAM,
                    boss: false,
                    scale: 1.0,
                    bounds: None,
                    own_states: None,
                    ..prefab
                }),
                Ok(MobPrefab::OBSERVED),
                "{}",
                mob.name
            );
            // Its body, reach and attack, its kind's: the defaults' (a meleeBasic's reach its f1,
            // the constructor's 2, a turret's its gate's, and a mob's fall -29 in every prefab but
            // `own`'s), the firefly's from afar; a Titan's own (meleeBoss, a box of its own) and
            // its minions' aside.
            let kind = &content.mob_kinds[&id];
            let attack = mob.shot.as_ref().map_or(MobAttack::Melee, |shot| {
                let basic = ShooterBasic::FIREFLY;
                let ranged = Ranged::of(&mob.ability, shot, &basic, &firefly_shooter());
                MobAttack::Ranged(ranged.unwrap())
            });
            let prefab = content.prefabs.get(&mob.prefab);
            let brain = prefab.and_then(|prefab| prefab.behaviour.as_ref());
            let melee = brain.filter(|brain| brain.is("meleeBasic"));
            let reach = melee.map_or(Behaviour::DEFAULT.reach, |melee| melee.reach);
            let gravity = prefab
                .and_then(|prefab| prefab.gravity)
                .unwrap_or(MOB_GRAVITY);
            let titan =
                titans.contains(&libretrv_content::tables::prefab_key(&mob.prefab).as_str());
            if !titan && (reach, gravity) != (Behaviour::DEFAULT.reach, MOB_GRAVITY) {
                own.push((mob.name.as_str(), reach, gravity));
            }
            // A turret's reach, its first ability's gate's from where it stands (`MobKind::of`).
            let gate = || {
                let first = prefab?.sequences.first()?.abilities.first()?;
                let first = content.prefabs.get(first)?;
                let shape = first.brain_shape.as_ref().map(|gate| gate.shape.extent());
                let finder = || {
                    first
                        .gate_finder
                        .as_deref()?
                        .shape
                        .as_ref()
                        .map(|s| s.extent())
                };
                shape.or_else(finder)
            };
            let turret = brain.is_some_and(|brain| brain.is("turret"));
            let reach = if turret {
                gate().unwrap_or(reach)
            } else {
                reach
            };
            let body = (MOB_BOUNDS, gravity, reach, attack);
            if !titans.contains(&libretrv_content::tables::prefab_key(&mob.prefab).as_str()) {
                assert_eq!(
                    (kind.bounds, kind.gravity, kind.reach, kind.attack.clone()),
                    body,
                    "{}",
                    mob.name
                );
            }
            // The stand-ins' bullet, the install's: its path, its 0xAE's numbers and its gravity
            // (not its hit, which the stand-in leaves at the schema's default).
            if mob.shot.is_some() {
                let ability = content.prefabs.get(&mob.ability).unwrap();
                let shooter = ability.shooter.as_deref().unwrap();
                assert_eq!(shooter.bullets, firefly_shooter().bullets);
                let pinned = |bullet: &Prefab| {
                    let p = bullet.projectile.as_deref().unwrap();
                    let numbers = (p.mask, p.group, p.life, p.pierce, p.faces_flight);
                    (numbers, p.shape.is_none(), bullet.gravity)
                };
                let bullet = content.prefabs.get(&shooter.bullets[0]).unwrap();
                assert_eq!(pinned(bullet), pinned(&firefly_bullet()));
            }
            // Each with abilities but one whose every sequence names none (the Spikebot, FACT).
            let sequences = content
                .prefabs
                .get(&mob.prefab)
                .map(|p| p.sequences.as_slice());
            let none = sequences.is_some_and(|all| all.iter().all(|s| s.abilities.is_empty()));
            let abilities = &catalog.prefab(id).unwrap().abilities;
            assert!(none || !abilities.is_empty(), "{}", mob.name);
            let data = install.read(&prefab_path(mob)).unwrap();
            let entity = binfab::parse_entity(&data).unwrap();
            let root = |wire| {
                let view = ComponentView::parse(wire, entity.component(wire).unwrap()).unwrap();
                view.sections()[0].clone()
            };
            let slots = root(wires::ABILITY_SLOTS);
            let empty = slots.items(0).unwrap().iter().all(|slot| {
                slot.as_object().is_some_and(|slot| {
                    matches!(slot.get(0), Some(Value::Pointer(binfab::Pointer::Null)))
                        && slot.get(1).and_then(Value::as_zigzag).is_some()
                })
            });
            assert!(empty, "{}: empty slots", mob.name);
            let stats = root(wires::STATS);
            assert!(
                stats
                    .items(0)
                    .unwrap()
                    .iter()
                    .all(|stat| stat.as_f32().is_some()),
                "{}: floats",
                mob.name
            );
            let ai = root(wires::AI);
            assert!(ai.str(4).is_some(), "{}: a name", mob.name);
            let attacks = ai.items(19).map_or(0, <[_]>::len);
            // The Sawblade's is empty: it never draws (FACT), nor does a piñata.
            let own = content.prefabs.get(&mob.prefab);
            let pinata = own.is_some_and(|own| content.lootboxes.pinata_tag(&own.tags).is_some());
            assert!(
                attacks >= 1 || mob.name == "moon_disk" || pinata,
                "{}: an attack list",
                mob.name
            );
            assert!(entity.component(wires::BEHAVIOUR).is_none(), "{}", mob.name);
            eprintln!(
                "{}: kind {:#04x}, {} components, {} slots, {} stats, {attacks} attacks",
                mob.name,
                entity.kind,
                entity.components.len(),
                slots.items(0).unwrap().len(),
                stats.items(0).unwrap().len()
            );
        }
        // FACT, their prefabs: a reach of their own, and a transform without f3 (the schema's -10).
        let wanted = [
            ("dragonboss_eggkeeper_candy_world", 10.0, MOB_GRAVITY),
            ("dragonboss_eggkeeper_water", 10.0, MOB_GRAVITY),
            ("dragonboss_eggkeeper_pirate_world", 10.0, MOB_GRAVITY),
            ("hellbug_ashen", 2.5, MOB_GRAVITY),
            ("lobber_radiant_airmine", 2.0, -10.0),
            ("affix_chicken_shadow", 2.0, -10.0),
        ];
        assert_eq!(own, wanted);
    }

    /// The strings of a list the schema reads.
    fn texts(value: Option<Val>) -> Vec<String> {
        let Some(Val::List(items)) = value else {
            return Vec::new();
        };
        let text = |item: Val| {
            if let Val::Str(text) = item {
                Some(text)
            } else {
                None
            }
        };
        items.into_iter().filter_map(text).collect()
    }

    /// A brain's sequences as the schema reads them: each one's abilities and weight.
    fn schema_sequences(value: Option<Val>) -> Vec<(Vec<String>, u32)> {
        let Some(Val::List(items)) = value else {
            return Vec::new();
        };
        let sequence = |item: Val| {
            let Val::Obj(sequence) = item else {
                return None;
            };
            let weight = match sequence.get(0, 2) {
                Some(Val::Int(weight)) => u32::try_from(*weight).unwrap_or(0),
                _ => 1,
            };
            Some((texts(sequence.get(0, 0).cloned()), weight))
        };
        items.into_iter().filter_map(sequence).collect()
    }

    /// A behaviour as the schema reads it: its class and numbers. The schema knows no field of a
    /// polymorphic class, so it has no default for a number left out: that one is the
    /// constructor's on both sides, and the test pins the numbers a prefab holds. It reads f2's
    /// double as its eight bytes.
    fn schema_behaviour(value: Option<Val>) -> Option<(String, f32, f32, f64, f32)> {
        let Some(Val::Obj(definition)) = value else {
            return None;
        };
        let numbers = match definition.get(0, 1) {
            Some(Val::Obj(numbers)) => numbers.clone(),
            _ => Obj::new(),
        };
        let float = |num, or| match numbers.get(0, num) {
            Some(Val::F32(value)) => *value,
            _ => or,
        };
        let give_up = match numbers.get(0, 2) {
            Some(Val::I64(bits)) => f64::from_bits(bits.cast_unsigned()),
            _ => Behaviour::DEFAULT.give_up,
        };
        let class = match definition.get(0, 0) {
            Some(Val::Str(class)) => class.clone(),
            _ => String::new(),
        };
        let default = Behaviour::DEFAULT;
        let (near, reach) = (float(0, default.near), float(1, default.reach));
        Some((class, near, reach, give_up, float(3, default.back_away)))
    }

    /// The prefab reader reads the roster and the dungeon chest as the schema does; counts only.
    #[test]
    fn the_prefab_reader_reads_the_roster_and_the_chest_as_the_schema_does() {
        let schema = libretrv_entity::Schema::get();
        let default = |wire, num| schema.component(wire)?.field(0, num)?.default_val();
        let mut empty = EntityBuilder::new(CREATURE_KIND, 0);
        for wire in [
            wires::HEALTH,
            wires::RIGID_BODY,
            wires::TEAM,
            wires::TRANSFORM,
        ] {
            empty.push(&Body::new(wire).unwrap());
        }
        let prefab = Prefab::read("npc/zq_empty", &empty.assemble()).unwrap();
        let body = prefab.rigid_body.unwrap();
        for (ours, wire, num) in [
            (prefab.health.map(Val::F64), wires::HEALTH, 22),
            (prefab.team.map(Val::I64), wires::TEAM, 1),
            (prefab.gravity.map(Val::F32), wires::TRANSFORM, 3),
            (Some(Val::Int(body.mask)), wires::RIGID_BODY, 11),
            (Some(Val::Int(body.group)), wires::RIGID_BODY, 12),
        ] {
            assert_eq!(ours, default(wire, num), "{wire:#x} f{num}");
        }
        let Some(install) = install() else { return };
        let data = Data::builtin();
        let chest = libretrv_world::dungeon_runs::Prop::Chest(
            libretrv_world::worlds::Biome::Sea,
            libretrv_world::dungeons::KitClass::Lair,
        );
        let roster = data.roster().map(|(_, mob)| mob.prefab.as_str());
        let paths: Vec<&str> = roster.chain([data.prop_prefab(chest)]).collect();
        for path in &paths {
            let bytes = install.read(&format!("prefabs/{path}.binfab")).unwrap();
            let prefab = Prefab::read(path, &bytes).unwrap();
            let entity = binfab::parse_entity(&bytes).unwrap();
            // What the schema reads, or its default for a field the component leaves out.
            let read = |wire, num| {
                let view = ComponentView::parse(wire, entity.component(wire)?).ok()?;
                view.field(num).or_else(|| default(wire, num))
            };
            let stats = (prefab.stats.as_ref())
                .map(|stats| Val::List(stats.iter().map(|stat| Val::F32(*stat)).collect()));
            let bounds = prefab.bounds.map(|bounds| Val::Floats(bounds.to_vec()));
            let body = (prefab.rigid_body).map(|body| (Val::Int(body.mask), Val::Int(body.group)));
            let slots = match read(wires::ABILITY_SLOTS, 0) {
                Some(Val::List(slots)) => Some(slots.len()),
                _ => None,
            };
            let tags = [texts(read(wires::TAGS, 0)), texts(read(wires::TAGS, 1))].concat();
            let sequences: Vec<(Vec<String>, u32)> = (prefab.sequences.iter())
                .map(|sequence| (sequence.abilities.clone(), sequence.weight))
                .collect();
            let behaviour = (prefab.behaviour.as_ref())
                .map(|b| (b.class.clone(), b.near, b.reach, b.give_up, b.back_away));
            let (health, team) = (prefab.health.map(Val::F64), prefab.team.map(Val::I64));
            assert_eq!(health, read(wires::HEALTH, 22), "{path}: health");
            assert_eq!(team, read(wires::TEAM, 1), "{path}: team");
            assert_eq!(stats, read(wires::STATS, 0), "{path}: stats");
            assert_eq!(bounds, read(0x2A, 0), "{path}: bounds");
            let gravity = prefab.gravity.map(Val::F32);
            assert_eq!(gravity, read(wires::TRANSFORM, 3), "{path}: gravity");
            let theirs = read(wires::RIGID_BODY, 11).zip(read(wires::RIGID_BODY, 12));
            assert_eq!(body, theirs, "{path}: rigid body");
            assert_eq!(prefab.slots, slots, "{path}: slots");
            assert_eq!(prefab.tags, tags, "{path}: tags");
            // Ours leaves out a sequence of no ability (the Spikebot's one).
            let mut theirs = schema_sequences(read(wires::AI, 19));
            theirs.retain(|(abilities, _)| !abilities.is_empty());
            assert_eq!(sequences, theirs, "{path}: sequences");
            let theirs = schema_behaviour(read(wires::BEHAVIOUR_HOST, 0));
            assert_eq!(behaviour, theirs, "{path}: behaviour");
        }
        eprintln!("{} prefabs, 10 fields each read alike", paths.len());
    }

    #[test]
    fn every_mob_of_the_table_is_born_on_the_mobs_team() {
        let Some(install) = install() else { return };
        let (catalog, _) = catalog(&install);
        let mut census: BTreeMap<i64, usize> = BTreeMap::new();
        let mut given = Vec::new();
        for (id, mob) in Data::builtin().roster() {
            // The prefab's own team, read apart from `MobPrefab::read`.
            let data = install.read(&prefab_path(mob)).unwrap();
            let entity = binfab::parse_entity(&data).unwrap();
            let body = entity.component(wires::TEAM);
            assert!(body.is_some(), "{}: a team", mob.name);
            let own = match ComponentView::parse(wires::TEAM, body.unwrap_or_default())
                .unwrap()
                .field(1)
            {
                Some(Val::I64(team)) => team,
                _ => 0,
            };
            *census.entry(own).or_default() += 1;
            // The team the client holds after the birth: the birth's, else the prefab's.
            let birth = catalog
                .birth(id, ABILITY, POSITION, HOME, YAW, HUB_TAG)
                .unwrap();
            let view = UpdateView::parse(&birth).unwrap();
            let born = match view.component(wires::TEAM) {
                Some(team) => {
                    given.push(mob.prefab.as_str());
                    team.field(1)
                }
                None => Some(Val::I64(own)),
            };
            assert_eq!(born, Some(Val::I64(protocol::MOB_TEAM)), "{}", mob.name);
        }
        eprintln!("the mob prefabs' teams (0x0C f1: prefabs): {census:?}");
        // The Spikebot's, the eye's and the affix chicken's prefabs hold 0, which their spawns
        // hand on (INFERRED).
        let spikebot = "npc/shadowtitan/spikewalker_minion_spikebot";
        let eye = "npc/shadowtitan/prophet_minion_eye";
        let chicken = "npc/affix_chicken_shadow";
        let wanted = [
            "npc/hoppet_greybox",
            "npc/howlug_greybox",
            chicken,
            spikebot,
            eye,
        ];
        assert_eq!(given, wanted);
        assert_eq!(
            census,
            BTreeMap::from([
                (0, 3),
                (1, 2),
                (protocol::MOB_TEAM, Data::builtin().roster().count() - 5)
            ])
        );
    }

    /// Where a birth is made: an ability id, a block centre and its home block, and a yaw.
    const ABILITY: u64 = 70_001;
    const POSITION: [f32; 3] = [66.5, 87.0, 3.5];
    const HOME: [i32; 3] = [66, 87, 3];
    const YAW: f32 = 1.25;
}

#[cfg(test)]
mod boss_tests {
    use super::*;
    use libretrv_content::Install;
    use std::path::PathBuf;

    fn install() -> Option<Install> {
        let root = PathBuf::from(std::env::var_os("TRV_INSTALL")?);
        root.join("manifest.txt")
            .is_file()
            .then(|| Install::open(root).expect("the install opens"))
    }

    #[test]
    fn a_boss_prefab_gives_its_sequences_as_moves_and_its_birth_holds_them() {
        let Some(install) = install() else {
            eprintln!("TRV_INSTALL is not set or not an install: skipped");
            return;
        };
        let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
        let catalog = MobCatalog::of(&content.prefabs, &content.data);
        let data = Data::builtin();
        let kinds: std::collections::BTreeMap<&str, &libretrv_world::MobKind> = (content.mob_kinds)
            .iter()
            .map(|(id, kind)| (data.mob(*id).name.as_str(), kind))
            .collect();
        // The Death Knight (FACT, its prefab): the basic attack (5), slam, wind-up punch and spike
        // bomb (1 each); the last one thrown.
        let knight = &kinds["death_knight_boss"];
        assert_eq!(knight.moves.len(), 4, "{:?}", knight.moves);
        let weights: Vec<u32> = knight.moves.iter().map(|mv| mv.weight).collect();
        assert_eq!(weights, [5, 1, 1, 1]);
        let thrown: Vec<bool> = knight.moves.iter().map(|mv| mv.thrown).collect();
        assert_eq!(thrown, [false, false, false, true]);
        assert!(
            knight
                .moves
                .iter()
                .all(|mv| (0.5..=4.0).contains(&mv.power))
        );
        // One whose first sequence is not the basic attack keeps that sequence as its basic move:
        // the Super Punchbot's slam (5), at its melee reach and power 1.
        let punchbot = &kinds["punchbot_boss"];
        let slam = punchbot.moves[0];
        assert_eq!(
            (slam.weight, slam.reach, slam.power),
            (5, punchbot.reach, 1.0)
        );
        // An ordinary mob has one sequence and no moves.
        assert!(kinds["spider"].moves.is_empty());
        let mob = Data::builtin().find("death_knight_boss").unwrap();
        assert_eq!(
            catalog.slot_ability(mob, 3).as_deref(),
            Some("abilities/npc/spike_bomb")
        );
        let ids = [(1, 900_002), (2, 900_003), (3, 900_004)];
        let view = MobView {
            slots: ids
                .map(|(slot, id)| (slot, libretrv_world::EntityId(id)))
                .to_vec(),
            ..plain_view(data, mob, 900_001, [0.5, 85.0, 0.5], [0, 85, 0], 0.0)
        };
        let birth = catalog.birth_of(mob, &view, HUB_TAG).unwrap();
        for path in [
            "abilities/npc/slam",
            "abilities/npc/winduppunch",
            "abilities/npc/spike_bomb",
        ] {
            assert!(
                birth.windows(path.len()).any(|w| w == path.as_bytes()),
                "{path} in its slots"
            );
        }
    }
}
