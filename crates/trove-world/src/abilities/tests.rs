//! The interaction's rules (module docs) on made-up abilities built through trove-content's
//! structs: two summons (one released at its end, its icicle gone at the next tick, one not), a
//! shooter and its bullet, which meets nothing, self-casts of every kind the module tells apart
//! (with and without effects, a unique effect, f20 false, a finder with f20 true and false, f9
//! true, a spawn, a haste of the bullets), a worn charm (0x12A) and one use the engine does not
//! run, with the effects they reach and a stun. Every number is made up; the ticks come every 40 ms
//! from a tick at 0, as troved's.

use trove_content::tables::{
    APPLY_EFFECTS_COMPONENT, Applies, ENERGY_VFX_COMPONENT, PERIODIC_COMPONENT, Periodic,
    Requirements, VARIANT_COMPONENT,
};
use trove_content::tables::{
    ApplyEffects, BARE_EFFECT_COMPONENT, BLAST_LEAP_USE, BlastLeap, ClassInfo, DamageInfo,
    DamageParameters, ENERGY_SET_COMPONENT, Effect as Component, EffectBase, EffectDetail,
    FINDER_COMPONENT, FUEL_CHANGE_COMPONENT, FUEL_TIERS_COMPONENT, Filter, Finder, FuelDef,
    FuelDefs, FuelMode, FuelTiers, HealingParameters, ITEM_EFFECTS_USE, ItemCatalog, ItemDef,
    ItemEffects, MeleeShape, NamedModifier, Prefab, Prefabs, Projectile, REMOVE_COMPONENT, Remove,
    SELF_CAST_USE, SHOOTER_USE, SUMMON_USE, SelfCast, SetEnergy, Shooter, SpawnPrefabs, Spawner,
    StatEffect, Stun, Summon, Trigger, prefab_key,
};
use trove_store::{AccountId, Actor, Store, WorldId};

use super::*;
use crate::ability_entities::PROJECTILE_SPEED;
use crate::effects::EffectMap;
use crate::stats::{ENERGY_REGEN, MAX_ENERGY, op};
use crate::{
    BlockCatalog, BlockKey, ClassCatalog, EntityIds, FlatWorlds, PlayerSeed, RegistryOptions,
    Strike, WorldContent,
};

const CRASH: &str = "abilities/test/crash";
const CRASH_ICICLE: &str = "abilities/test/crash_icicle";
const SHARDS: &str = "abilities/test/shards";
const SHARDS_BULLET: &str = "abilities/test/shards_bullet";
const WARD: &str = "abilities/test/ward";
const WARD_EFFECT: &str = "abilities/test/ward_effect";
const STILL: &str = "abilities/test/still";
const ROLL: &str = "abilities/test/roll";
const HOLD: &str = "abilities/test/hold";
const GUARD: &str = "abilities/test/guard";
const GUARD_EFFECT: &str = "abilities/test/guard_effect";
const BRAND: &str = "abilities/test/brand";
const CHILL: &str = "abilities/test/chill";
const CHILL_BRAND: &str = "abilities/test/chill_brand";
const LATER: &str = "abilities/test/later";
const BURST: &str = "abilities/test/burst";
const BURST_BRAND: &str = "abilities/test/burst_brand";
const BURST_SPAWNER: &str = "abilities/test/burst_spawner";
const BURST_BLAST: &str = "abilities/test/burst_blast";
const DAZE: &str = "abilities/test/daze";
const HASTE: &str = "abilities/test/haste";
const HASTE_EFFECT: &str = "abilities/test/haste_effect";
const CHARM: &str = "abilities/test/charm";
const CHARM_EFFECT: &str = "abilities/test/charm_effect";
const RALLY: &str = "abilities/test/rally";
const RALLY_EFFECT: &str = "abilities/test/rally_effect";
const HIT_RALLY: &str = "abilities/test/hit_rally";
const CLOAK: &str = "abilities/test/cloak";
const CLOAK_EFFECT: &str = "abilities/test/cloak_effect";
/// The dodge, an Other, which the catalog tags `nointeractiondespawn` as the install does.
const DODGE: &str = "ability_dodge";
const FILL: &str = "abilities/test/fill";
const FILL_EFFECT: &str = "abilities/test/fill_effect";
const STARS: &str = "abilities/test/stars";
/// The fuel tiers, `<TIERS>_<name>`, and their tiers' effects, `<TIERS>/<name>` ([`fuel_tiers`]).
const TIERS: &str = "abilities/test/tiers";
const SUN: &str = "abilities/test/sun";
const DUSK: &str = "abilities/test/dusk";
const NOON: &str = "abilities/test/noon";
const DUSK_MARK: &str = "abilities/test/dusk_mark";
const NOON_MARK: &str = "abilities/test/noon_mark";
const SAP: &str = "abilities/test/sap";
const SIP: &str = "abilities/test/sip";
const GULP: &str = "abilities/test/gulp";
const TOGGLE: &str = "abilities/test/toggle";
const TOGGLE_EFFECT: &str = "abilities/test/toggle_effect";
const TOGGLE_BUFF: &str = "abilities/test/toggle_buff";
const DOUSE: &str = "abilities/test/douse";
const MOON: &str = "abilities/test/moon";
const MOON_SET: &str = "abilities/test/moon_set";
const LEAP: &str = "abilities/test/leap";
const SOFT_LEAP: &str = "abilities/test/soft_leap";
const KEEN: &str = "abilities/test/keen";
const GLOW: &str = "abilities/test/glow";
const GLOW_TIMER: &str = "abilities/test/glow_timer";
const GLOW_SPAWNER: &str = "abilities/test/glow_spawner";
const GLOW_VFX: &str = "abilities/test/glow_vfx";

const CRASH_ITEM: u64 = 9_001;
const SHARDS_ITEM: u64 = 9_002;
const WARD_ITEM: u64 = 9_003;
const STILL_ITEM: u64 = 9_004;
const ROLL_ITEM: u64 = 9_005;
const HOLD_ITEM: u64 = 9_006;
const GUARD_ITEM: u64 = 9_007;
const BRAND_ITEM: u64 = 9_008;
const CHILL_ITEM: u64 = 9_009;
const LATER_ITEM: u64 = 9_010;
const BURST_ITEM: u64 = 9_011;
const BURST_BRAND_ITEM: u64 = 9_012;
const HASTE_ITEM: u64 = 9_013;
const VOLLEY_ITEM: u64 = 9_014;
const CHARM_ITEM: u64 = 9_015;
const CHILL_BRAND_ITEM: u64 = 9_016;
const SECOND_CHARM_ITEM: u64 = 9_017;
const CLOAK_ITEM: u64 = 9_018;
const FILL_ITEM: u64 = 9_019;
const STARS_ITEM: u64 = 9_020;
const SUN_ITEM: u64 = 9_021;
const TOGGLE_ITEM: u64 = 9_022;
const MOON_ITEM: u64 = 9_023;
const LEAP_ITEM: u64 = 9_024;
const SOFT_LEAP_ITEM: u64 = 9_025;
const KEEN_ITEM: u64 = 9_026;
const GLOW_ITEM: u64 = 9_027;

const VOLLEY: &str = "abilities/test/volley";
/// The volley's bullets, in turn; the second faces its flight (0xAE f14).
const VOLLEY_BULLETS: [&str; 5] = [
    "abilities/test/volley_0",
    "abilities/test/volley_1",
    "abilities/test/volley_2",
    "abilities/test/volley_3",
    "abilities/test/volley_4",
];

const OWNER: SessionId = SessionId(1);
const VIEWER: SessionId = SessionId(2);
const OWNER_ENTITY: EntityId = EntityId(5_001);

/// The summon's cast slow: MovementSpeed × 0.4.
fn slow() -> Modifier {
    Modifier {
        stat: 8,
        op: op::MULTIPLY,
        amount: 0.4,
        label: String::new(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// A summon costing 12 with a cooldown of 0.62 s and its cast slow, releasing [`CRASH_ICICLE`].
fn crash() -> AbilityUse {
    AbilityUse {
        path: prefab_key(CRASH),
        components: vec![SUMMON_USE, 0x146],
        kind: UseKind::Summon(Summon {
            count: 1,
            range: 4.0,
            width: 0.0,
            cost: 12.0,
            weapon: false,
            cooldown: 0.62,
            cast_modifiers: vec![slow()],
            release: 1,
            end_state: "idle".into(),
            height: 3.5,
            aim_marker: String::new(),
            use_target: true,
            scale: true,
            charges: 1,
        }),
        spawner: Some(Spawner {
            prefab: prefab_key(CRASH_ICICLE),
            ..Spawner::default()
        }),
        ..AbilityUse::default()
    }
}

/// The summon with an f13 neither 0 nor 1, which summons at a point the note does not give.
fn hold() -> AbilityUse {
    let mut hold = crash();
    hold.path = prefab_key(HOLD);
    if let UseKind::Summon(summon) = &mut hold.kind {
        summon.release = 2;
    }
    hold
}

/// A shooter costing nothing, with no cooldown, of [`SHARDS_BULLET`].
fn shards() -> AbilityUse {
    AbilityUse {
        path: prefab_key(SHARDS),
        components: vec![SHOOTER_USE],
        kind: UseKind::Shooter(Shooter {
            speed: 120.0,
            life: 0.25,
            cost: 0,
            state: "ranged_shoot".into(),
            bullets: vec![prefab_key(SHARDS_BULLET)],
            interruptible: true,
            cast_modifiers: Vec::new(),
            keep_shooting: true,
            fuel_type: 0,
            fuel_amount: 0.0,
            pierces_bodies: false,
            pierces_terrain: false,
            cooldown: 0.0,
            bone: "VFX_shoot".into(),
            lead: 0.0,
            charges: 1,
        }),
        ..AbilityUse::default()
    }
}

/// [`shards`] with the five bullets of [`VOLLEY_BULLETS`].
fn volley() -> AbilityUse {
    let mut volley = shards();
    volley.path = prefab_key(VOLLEY);
    if let UseKind::Shooter(shooter) = &mut volley.kind {
        shooter.bullets = VOLLEY_BULLETS.iter().map(|path| prefab_key(path)).collect();
    }
    volley
}

/// [`shards_bullet`] at `path`, facing its flight when `faces_flight`.
fn volley_bullet(path: &str, faces_flight: bool) -> Prefab {
    let mut bullet = shards_bullet();
    bullet.path = prefab_key(path);
    if let Some(projectile) = &mut bullet.projectile {
        projectile.faces_flight = faces_flight;
    }
    bullet
}

/// A self-cast of `cost` and `cooldown`, applying `effects` at its begin.
fn self_cast(path: &str, cost: i64, cooldown: f64, effects: Vec<String>) -> AbilityUse {
    AbilityUse {
        path: prefab_key(path),
        components: vec![SELF_CAST_USE],
        kind: UseKind::SelfCast(SelfCast {
            state: "shield".into(),
            effects,
            cooldown,
            cooldown_vfx: "$VFX_TEST_READY".into(),
            cooldown_sound: "$SFX_TEST_READY".into(),
            cost,
            field_8: true,
            deferred: false,
            field_11: false,
            weapon_check: false,
            field_16: false,
            toggle: false,
            toggle_wait: 0.0,
            field_19: f64::MIN,
            field_20: true,
            charges: 2,
        }),
        ..AbilityUse::default()
    }
}

/// A self-cast costing 44 less 4 by `useCost`, with a cooldown of 20 s halved by `cooldown`.
fn ward() -> AbilityUse {
    AbilityUse {
        modifiers: vec![
            NamedModifier {
                name: AbilityUse::USE_COST.into(),
                op: NamedModifier::ADD,
                amount: -4.0,
            },
            NamedModifier {
                name: AbilityUse::COOLDOWN.into(),
                op: NamedModifier::MULTIPLY,
                amount: 0.5,
            },
        ],
        ..self_cast(WARD, 44, 20.0, vec![prefab_key(WARD_EFFECT)])
    }
}

/// `ability`, a self-cast, with its use changed by `change`.
fn with_cast(mut ability: AbilityUse, change: impl FnOnce(&mut SelfCast)) -> AbilityUse {
    if let UseKind::SelfCast(cast) = &mut ability.kind {
        change(cast);
    }
    ability
}

/// A self-cast of the bar's slot type 3 costing 10 with a cooldown of 5 s and two charges,
/// putting the unique [`GUARD_EFFECT`] on its caster.
fn guard() -> AbilityUse {
    AbilityUse {
        slot_type: Some(3),
        ..self_cast(GUARD, 10, 5.0, vec![prefab_key(GUARD_EFFECT)])
    }
}

/// The neon ninja's step NN8: a fill of pool 2 by one, and three fuel tiers on it whose tiers put
/// on bare effects: `last_1` at 1 and `last_2` at 2, the last crossed alone; `each_1` at 1 and
/// `each_2` at 2, each crossed (s1.f2); `hold_2` at 2, holding begins (s1.f4).
fn fuel_tiers() -> Vec<Prefab> {
    let bare = |name: &str| {
        let (path, detail) = (format!("{TIERS}/{name}"), EffectDetail::Bare);
        effect(&path, BARE_EFFECT_COMPONENT, f32::MIN, false, detail)
    };
    let fill = EffectDetail::Fuel {
        kind: 2,
        amount: 1.0,
    };
    let mut prefabs = vec![
        effect(FILL_EFFECT, FUEL_CHANGE_COMPONENT, 0.0, false, fill),
        tiers("last", &[(1.0, "last_1"), (2.0, "last_2")], false, false),
        tiers("each", &[(1.0, "each_1"), (2.0, "each_2")], true, false),
        tiers("hold", &[(2.0, "hold_2")], false, true),
    ];
    prefabs.extend(["last_1", "last_2", "each_1", "each_2", "hold_2"].map(bare));
    prefabs
}

/// Fuel tiers `<TIERS>_<name>` on pool 2, never ending, each tier putting on `<TIERS>/<tier>`.
fn tiers(name: &str, tiers: &[(f32, &str)], cumulative: bool, holds_begins: bool) -> Prefab {
    let tiers = (tiers.iter()).map(|(level, tier)| (*level, vec![format!("{TIERS}/{tier}")]));
    let detail = EffectDetail::FuelTiers(FuelTiers {
        kind: 2,
        tiers: tiers.collect(),
        cumulative,
        holds_begins,
        ends_tiers: true,
    });
    let path = format!("{TIERS}_{name}");
    effect(&path, FUEL_TIERS_COMPONENT, f32::MIN, false, detail)
}

/// Pool 2, emptied ten seconds after its last change and not at a class switch.
fn pools() -> FuelDefs {
    let def = FuelDef {
        max: 3.0,
        mode: FuelMode::Reset,
        rate: 10.0,
        flags: Vec::new(),
    };
    FuelDefs::from_defs([(2, def)])
}

/// An effect prefab of `component` lasting `duration` seconds, `unique` or not.
fn effect(path: &str, component: u64, duration: f32, unique: bool, detail: EffectDetail) -> Prefab {
    // A bare one shows a particle effect (0x2C), so that it is told.
    let shown = (component == BARE_EFFECT_COMPONENT).then_some(0x2C);
    Prefab {
        path: prefab_key(path),
        components: [component].into_iter().chain(shown).collect(),
        effect: Some(Component {
            component,
            base: EffectBase {
                world_check: true,
                duration,
                player_factor: 1.0,
                unique,
                immunity: Vec::new(),
                removable: false,
                factor: 1.0,
            },
            detail,
        }),
        ..Prefab::default()
    }
}

/// The guard's two mods: MovementSpeed + 12 and SpellDamage × 1.5, the effect their source.
fn guard_mods() -> Vec<Modifier> {
    let mut faster = slow();
    faster.op = op::ADD;
    faster.amount = 12.0;
    faster.label = "testguard".into();
    let mut stronger = slow();
    stronger.stat = 1;
    stronger.amount = 1.5;
    stronger.label = "testguard".into();
    vec![faster, stronger]
}

/// The haste's mod: ShootProjectileSpeedMultiplier × 2.
fn haste_mods() -> Vec<Modifier> {
    let mut faster = slow();
    faster.stat = i64::try_from(PROJECTILE_SPEED).unwrap();
    faster.amount = 2.0;
    faster.label = "testhaste".into();
    vec![faster]
}

/// [`SHARDS_BULLET`]: a projectile of no shape and no collision mask, which meets nothing and
/// flies its shooter's 0.25 s out.
fn shards_bullet() -> Prefab {
    Prefab {
        path: prefab_key(SHARDS_BULLET),
        components: vec![0x2E, 0xAE],
        projectile: Some(Projectile {
            life: 9.0,
            hit: DamageParameters {
                hit: DamageInfo::DEFAULT,
                on_hit: String::new(),
                second_effect: String::new(),
            },
            impact_vfx: String::new(),
            impact_sound: String::new(),
            mask: 0,
            shape: None,
            field_19: -1,
            ..Projectile::default()
        }),
        ..Prefab::default()
    }
}

/// [`CRASH_ICICLE`]: a falling projectile of no shape that lives 10 ms, so that it is gone at the
/// tick after its release.
fn crash_icicle() -> Prefab {
    let mut icicle = volley_bullet(CRASH_ICICLE, false);
    icicle.gravity = Some(-24.0);
    if let Some(projectile) = &mut icicle.projectile {
        projectile.life = 0.01;
    }
    icicle
}

/// The effects the abilities reach, and a stun of 0.5 s that none does.
/// A trigger at `path` of its holder's hits when `on_dealt` and of its begins of an item of the
/// slot type `on_begin`, putting on the bare [`RALLY_EFFECT`].
fn rally(path: &str, on_dealt: bool, on_begin: i64) -> Prefab {
    trigger(path, RALLY_EFFECT, |trigger| {
        trigger.on_dealt = on_dealt;
        trigger.on_begin = on_begin;
    })
}

/// A trigger (0x12C) of `applies` on its holder that never ends, cast by it, its event set by
/// `hears`.
fn trigger(path: &str, applies: &str, hears: impl FnOnce(&mut Trigger)) -> Prefab {
    let mut trigger = Trigger {
        applies: trove_content::tables::Applies {
            effect: prefab_key(applies),
            by_holder: true,
            ..Default::default()
        },
        on_taken: false,
        on_taken_by_brain: false,
        on_dealt: false,
        on_death: false,
        on_critical: false,
        on_near_death: false,
        dead_tag: String::new(),
        on_fell: false,
        fell_unheard_effects: false,
        on_saved: false,
        on_low_victim: false,
        every: 1,
        dealt_tag: String::new(),
        blocked_tags: Vec::new(),
        on_healed: false,
        health_share: 0.0,
        on_begin: -1,
        removes_at_end: false,
        energy_at_most: None,
        energy_at_least: None,
        chance: 1.0,
        cooldown: 0.0,
        on_holder: true,
        unread: Vec::new(),
    };
    hears(&mut trigger);
    effect(path, 0x12C, f32::MIN, false, EffectDetail::Trigger(trigger))
}

/// A 0x1D6 of `energy` flat energy and no health.
fn energy_heal(path: &str, energy: i64) -> Prefab {
    let heal = HealingParameters {
        energy,
        ..HealingParameters::default()
    };
    effect(path, 0x1D6, f32::MIN, false, EffectDetail::Heal(heal))
}

/// `prefab` with an own 0x1DE asking for the quick-slot mode 0.
fn gated(prefab: Prefab) -> Prefab {
    let gate = Requirements {
        conditions: vec![Condition::QuickSlotMode(vec![0])],
        of_controller: false,
    };
    Prefab {
        requirements: Some(gate),
        ..prefab
    }
}

fn effects() -> Prefabs {
    let spawn = SpawnPrefabs {
        spawn_type: 0,
        rank: 0,
        place: "Basic".to_owned(),
        random: None,
        ring: None,
        prefabs: vec![prefab_key(BURST_BLAST)],
        stats: vec![1],
        field_14: Vec::new(),
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    };
    let volley = VOLLEY_BULLETS
        .iter()
        .enumerate()
        .map(|(k, path)| volley_bullet(path, k == 1));
    let marks = [DUSK_MARK, NOON_MARK]
        .map(|path| effect(path, BARE_EFFECT_COMPONENT, 0.5, false, EffectDetail::Bare));
    Prefabs::from_prefabs(volley.chain(fuel_tiers()).chain(marks).chain([
        shards_bullet(),
        crash_icicle(),
        Prefab {
            // Refreshable by its own caster (f6, f18), as a refresh needs since gaps step G4.
            refreshes: trove_content::tables::Refreshes {
                refreshable: true,
                most: 0,
                own_caster: true,
            },
            ..effect(
                WARD_EFFECT,
                BARE_EFFECT_COMPONENT,
                6.0,
                false,
                EffectDetail::Bare,
            )
        },
        effect(
            GUARD_EFFECT,
            0x110,
            0.5,
            true,
            EffectDetail::Stats(StatEffect {
                modifiers: guard_mods(),
                holder_is_source: false,
            }),
        ),
        effect(
            BURST_SPAWNER,
            0x11A,
            f32::MIN,
            false,
            EffectDetail::Spawn(spawn),
        ),
        effect(
            BURST_BLAST,
            BARE_EFFECT_COMPONENT,
            1.0,
            false,
            EffectDetail::Bare,
        ),
        effect(
            HASTE_EFFECT,
            0x110,
            0.5,
            false,
            EffectDetail::Stats(StatEffect {
                modifiers: haste_mods(),
                holder_is_source: false,
            }),
        ),
        effect(
            CHARM_EFFECT,
            BARE_EFFECT_COMPONENT,
            f32::MIN,
            false,
            EffectDetail::Bare,
        ),
        // A trigger of the begins of slot type 3's items, and one of its holder's hits.
        rally(RALLY, false, 3),
        rally(HIT_RALLY, true, -1),
        // Energy-share triggers: at or below 0 with a cooldown of 3 s, and at or above a half.
        trigger(DUSK, DUSK_MARK, |dusk| {
            dusk.energy_at_most = Some(0.0);
            dusk.cooldown = 3.0;
        }),
        trigger(NOON, NOON_MARK, |noon| noon.energy_at_least = Some(0.5)),
        // An energy set of 0 at its start and its end.
        effect(
            MOON_SET,
            ENERGY_SET_COMPONENT,
            f32::MIN,
            false,
            EffectDetail::SetEnergy(SetEnergy {
                start: 0.0,
                end: 0.0,
                most: -1,
            }),
        ),
        // A worn timer of 0.5 s and its held spawner, both asked for adventure mode, and the
        // energy VFX the spawner holds, none ending.
        gated(effect(
            GLOW_TIMER,
            PERIODIC_COMPONENT,
            f32::MIN,
            false,
            EffectDetail::Periodic(Periodic {
                applies: Applies {
                    effect: prefab_key(GLOW_SPAWNER),
                    by_holder: true,
                    ..Applies::default()
                },
                period: 0.5,
                always: false,
                at_once: false,
            }),
        )),
        gated(effect(
            GLOW_SPAWNER,
            APPLY_EFFECTS_COMPONENT,
            f32::MIN,
            false,
            EffectDetail::Apply(ApplyEffects {
                effects: vec![prefab_key(GLOW_VFX)],
                held: true,
                ends_children: true,
                ..ApplyEffects::default()
            }),
        )),
        effect(
            GLOW_VFX,
            ENERGY_VFX_COMPONENT,
            f32::MIN,
            false,
            EffectDetail::EnergyVfx { runs: false },
        ),
        energy_heal(SAP, -10),
        energy_heal(SIP, 5),
        energy_heal(GULP, 20),
        effect(
            RALLY_EFFECT,
            BARE_EFFECT_COMPONENT,
            f32::MIN,
            false,
            EffectDetail::Bare,
        ),
        // A held 0x5C, told by its icon, whose child (the haste) goes with it (s1.f3) and which a
        // begin ends (s1.f6), as the neon ninja's stealth.
        effect(
            CLOAK_EFFECT,
            0x5C,
            2.5,
            false,
            EffectDetail::Apply(ApplyEffects {
                effects: vec![prefab_key(HASTE_EFFECT)],
                held: true,
                ends_children: true,
                ends_at_begin: true,
                icon: "ui/test/cloak.png".into(),
                ..ApplyEffects::default()
            }),
        ),
        // A toggle's held 0x5C, told by its icon, whose never-ending haste goes with it, and a
        // 0x2F6 of it.
        effect(
            TOGGLE_EFFECT,
            0x5C,
            f32::MIN,
            false,
            EffectDetail::Apply(ApplyEffects {
                effects: vec![prefab_key(TOGGLE_BUFF)],
                held: true,
                ends_children: true,
                icon: "ui/test/toggle.png".into(),
                ..ApplyEffects::default()
            }),
        ),
        effect(
            TOGGLE_BUFF,
            0x110,
            f32::MIN,
            false,
            EffectDetail::Stats(StatEffect {
                modifiers: haste_mods(),
                holder_is_source: false,
            }),
        ),
        effect(
            DOUSE,
            REMOVE_COMPONENT,
            0.0,
            false,
            EffectDetail::Remove(Remove {
                paths: vec![prefab_key(TOGGLE_EFFECT)],
                tags: Vec::new(),
            }),
        ),
        effect(
            DAZE,
            0x1E4,
            0.5,
            true,
            EffectDetail::Stun(Stun {
                freezes_animation: true,
                field_3: false,
            }),
        ),
    ]))
}

/// The abilities and the effects they reach, each assessed as the install's are.
fn content() -> (AbilityUses, Prefabs) {
    let effects = effects();
    let roll = AbilityUse {
        path: prefab_key(ROLL),
        components: vec![0x7E2],
        kind: UseKind::Other(0x7E2),
        ..AbilityUse::default()
    };
    let brand = with_cast(
        self_cast(BRAND, 0, 0.0, vec![prefab_key(WARD_EFFECT)]),
        |cast| {
            cast.field_20 = false;
        },
    );
    let chill = AbilityUse {
        components: vec![SELF_CAST_USE, FINDER_COMPONENT],
        finder: Some(Finder {
            count: 5,
            source: "Chunk".into(),
            shape: Some(MeleeShape::Sphere { radius: 6.0 }),
            bone: None,
            offset: [0.0; 3],
            types: vec![0, 44],
            everywhere: false,
            filter: Filter::Set {
                all: true,
                members: vec![Filter::class("Hostile"), Filter::class("Hurtable")],
            },
            sort: "Random".into(),
            sort_types: Vec::new(),
        }),
        ..self_cast(CHILL, 0, 0.0, vec![prefab_key(WARD_EFFECT)])
    };
    let chill_brand = AbilityUse {
        path: prefab_key(CHILL_BRAND),
        ..with_cast(chill.clone(), |cast| cast.field_20 = false)
    };
    let later = with_cast(
        self_cast(LATER, 0, 0.0, vec![prefab_key(WARD_EFFECT)]),
        |cast| {
            cast.deferred = true;
        },
    );
    // A worn charm whose 0x12A puts on a bare effect that never ends.
    let charm = AbilityUse {
        path: prefab_key(CHARM),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(CHARM_EFFECT)],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    // Blast leaps that gain 13, with f18 and without.
    let leap = |path: &str, pays_always| AbilityUse {
        path: prefab_key(path),
        components: vec![BLAST_LEAP_USE],
        kind: UseKind::BlastLeap(BlastLeap {
            cost: -13,
            pays_always,
            ..BlastLeap::default()
        }),
        ..AbilityUse::default()
    };
    let moon = AbilityUse {
        path: prefab_key(MOON),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(MOON_SET)],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    // A picker asking for 99 % energy, and a worn item of the timer.
    let keen = AbilityUse {
        path: prefab_key(KEEN),
        components: vec![VARIANT_COMPONENT],
        plays: Some(3),
        requirements: Requirements {
            conditions: vec![Condition::EnergyPercent {
                low: 0.99,
                high: 0.0,
                mode: 0,
            }],
            of_controller: false,
        },
        ..AbilityUse::default()
    };
    let glow = AbilityUse {
        path: prefab_key(GLOW),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(GLOW_TIMER)],
            casts: true,
        }),
        ..AbilityUse::default()
    };
    let uses = AbilityUses::from_uses([
        keen,
        glow,
        leap(LEAP, true),
        leap(SOFT_LEAP, false),
        moon,
        crash(),
        hold(),
        shards(),
        volley(),
        ward(),
        // Of slot type −1, as some bag items are.
        AbilityUse {
            slot_type: Some(-1),
            ..self_cast(STILL, 0, 0.0, Vec::new())
        },
        roll,
        charm,
        guard(),
        brand,
        chill,
        chill_brand,
        later,
        self_cast(BURST, 0, 0.0, vec![prefab_key(BURST_SPAWNER)]),
        self_cast(HASTE, 0, 0.0, vec![prefab_key(HASTE_EFFECT)]),
        self_cast(CLOAK, 0, 0.0, vec![prefab_key(CLOAK_EFFECT)]),
        self_cast(FILL, 0, 0.0, vec![prefab_key(FILL_EFFECT)]),
        self_cast(SUN, 60, 0.0, Vec::new()),
        // A toggle of slot type 3 costing 30, whose off press waits 0.5 s.
        AbilityUse {
            slot_type: Some(3),
            ..with_cast(
                self_cast(TOGGLE, 30, 0.0, vec![prefab_key(TOGGLE_EFFECT)]),
                |cast| {
                    cast.toggle = true;
                    cast.toggle_wait = 0.5;
                },
            )
        },
        AbilityUse {
            path: prefab_key(STARS),
            components: vec![ITEM_EFFECTS_USE],
            kind: UseKind::ItemEffects(ItemEffects {
                effects: ["last", "each", "hold"]
                    .map(|name| format!("{TIERS}_{name}"))
                    .into(),
                casts: false,
            }),
            ..AbilityUse::default()
        },
        with_cast(
            self_cast(BURST_BRAND, 0, 0.0, vec![prefab_key(BURST_SPAWNER)]),
            |cast| {
                cast.field_20 = false;
            },
        ),
    ])
    .with_readiness(&effects);
    (uses, effects)
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// A hub with the owner and a viewer, its clock at a tick at 0, the owner's bullets at 1 × their
/// shooter's speed.
struct Rig {
    store: Store,
    registry: Registry,
    hub: WorldId,
    t0: Instant,
    /// The draws of the owner's bullets fired so far, oldest first (`Rig::fired`).
    fired: Vec<u64>,
}

impl Rig {
    /// The owner with a maximum energy of 100, no regeneration and stat 18 at `cooldown_speed`.
    fn new(cooldown_speed: f32) -> Self {
        let mut store = Store::open_in_memory().unwrap();
        let classes = ["knight", "testmage"].map(|id| ClassInfo {
            id: id.into(),
            display_key: None,
            display_name: None,
            is_variant: false,
        });
        let blocks =
            BlockCatalog::from_keys([BlockKey::path("placeable/block/textured/stone_01")]).unwrap();
        let (abilities, effects) = content();
        assert!(abilities.engine_ready(CRASH) && abilities.engine_ready(WARD));
        assert!(
            abilities.engine_ready(HOLD),
            "its f13 is the interaction's rule"
        );
        assert!(!abilities.engine_ready(ROLL));
        assert!(
            abilities.engine_ready(CHILL_BRAND),
            "its f20 is the interaction's rule"
        );
        for cast in [GUARD, BRAND, CHILL, LATER, BURST, BURST_BRAND, HASTE] {
            assert!(abilities.engine_ready(cast), "{cast}");
        }
        let content = Arc::new(
            WorldContent::new(blocks, ClassCatalog::from_classes(&classes).unwrap())
                .with_abilities(abilities)
                .with_prefabs(effects)
                .with_items(ItemCatalog::from_items(vec![ItemDef {
                    tags: vec!["nointeractiondespawn".into()],
                    ..ItemDef::new(DODGE)
                }]))
                .with_fuels(pools()),
        );
        let factory = FlatWorlds::new(&content.blocks).unwrap();
        let mut registry = Registry::new(
            content,
            Box::new(factory),
            RegistryOptions::default(),
            EntityIds::new(1),
        );
        let hub = registry.ensure_hub(&mut store).unwrap();
        let owner = allowed(&mut store, "test-glyph-0101", "Alice");
        let viewer = allowed(&mut store, "test-glyph-0102", "Bob");
        let mut seed = PlayerSeed::new(owner).with_entity(OWNER_ENTITY);
        let base = &mut seed.base_stats;
        base[MAX_ENERGY] = 100.0;
        base[ENERGY_REGEN] = 0.0;
        base[COOLDOWN_SPEED] = cooldown_speed;
        base[PROJECTILE_SPEED] = 1.0;
        registry.join_hub(&mut store, OWNER, seed).unwrap();
        registry
            .join_hub(&mut store, VIEWER, PlayerSeed::new(viewer))
            .unwrap();
        let mut rig = Self {
            store,
            registry,
            hub,
            t0: Instant::now(),
            fired: Vec::new(),
        };
        rig.tick(0);
        rig
    }

    fn at(&self, millis: u64) -> Instant {
        self.t0 + ms(millis)
    }

    fn input(&mut self, millis: u64, input: AbilityInput) -> Vec<Outgoing> {
        let now = self.at(millis);
        let events = self.registry.ability_input(OWNER, input, now);
        self.record(&events);
        events
    }

    /// Keeps the draws of the bullets `events` tell the owner of: the shots the hand-off fired
    /// (module docs).
    fn record(&mut self, events: &[Outgoing]) {
        self.fired.extend(
            events
                .iter()
                .filter(|out| out.to == OWNER)
                .filter_map(|out| match out.event {
                    WorldEvent::BulletFired { draw, .. } => Some(draw),
                    _ => None,
                }),
        );
    }

    fn begin(&mut self, millis: u64, item: u64, counter: i64, path: &str) -> Vec<Outgoing> {
        let input = AbilityInput::Begin {
            item,
            counter,
            path: path.into(),
            hit: ShotHit::Full,
        };
        self.input(millis, input)
    }

    fn end(&mut self, millis: u64, counter: i64, path: &str) -> Vec<Outgoing> {
        let input = AbilityInput::End {
            counter,
            path: path.into(),
            until: None,
        };
        self.input(millis, input)
    }

    fn shot(&mut self, millis: u64, counter: i64) -> Vec<Outgoing> {
        let input = AbilityInput::Shot {
            counter,
            origin: [1.0, 2.0, 3.0],
            direction: [0.0, 0.0, 1.0],
        };
        self.input(millis, input)
    }

    fn tick(&mut self, millis: u64) -> Vec<Outgoing> {
        let now = self.at(millis);
        let events = self.registry.tick(now);
        self.record(&events);
        events
    }

    /// The ticks from `from` to `to` ms, every 40 ms, each with its events.
    fn ticks(&mut self, from: u64, to: u64) -> Vec<(u64, Vec<Outgoing>)> {
        (from..=to)
            .step_by(40)
            .map(|millis| (millis, self.tick(millis)))
            .collect()
    }

    fn player(&mut self) -> &mut Player {
        self.registry.player_mut(OWNER).unwrap()
    }

    fn interaction(&mut self) -> &Interaction {
        self.player().interaction()
    }

    fn aim(&mut self, millis: u64, counter: i64, aim: Aim) -> Vec<Outgoing> {
        let input = AbilityInput::Aim {
            counter,
            direction: aim.direction,
            target: aim.target,
        };
        self.input(millis, input)
    }

    /// The draws of the owner's bullets fired so far, oldest first: one for each shot the
    /// hand-off fired, their Shots' arrivals at least 0.1 s apart (the bullets' rate cap,
    /// [`crate::ability_entities`]).
    fn fired(&self) -> Vec<u64> {
        self.fired.clone()
    }

    /// `prefab` put on the owner at `millis` by the owner as an applier, from `source`: its id.
    fn put_on_owner(&mut self, millis: u64, prefab: &str, source: Option<i64>) -> EntityId {
        let now = self.at(millis);
        let hub = self.hub;
        let instance = self.registry.instance_mut(hub).unwrap();
        let applied = instance.sim.apply(
            (OWNER_ENTITY, OWNER_ENTITY, source),
            prefab,
            Via::Applier,
            now,
        );
        match applied.outcome() {
            Some(crate::effects::Outcome::Added(id)) => *id,
            other => panic!("{other:?}"),
        }
    }

    /// The prefabs of the effects the owner holds, in id order.
    fn held(&self) -> Vec<String> {
        self.registry
            .instance(self.hub)
            .unwrap()
            .effects()
            .on(OWNER_ENTITY)
            .map(|effect| effect.prefab.clone())
            .collect()
    }
}

fn allowed(store: &mut Store, glyph: &str, name: &str) -> AccountId {
    let admin = Actor::Admin { uid: 1000, pid: 1 };
    store.accounts().allow(admin, glyph, Some(name)).unwrap().id
}

/// The events of `events` that go to `to`, in order.
fn to(events: &[Outgoing], to: SessionId) -> Vec<&WorldEvent> {
    events
        .iter()
        .filter(|outgoing| outgoing.to == to)
        .map(|outgoing| &outgoing.event)
        .collect()
}

fn started() -> WorldEvent {
    WorldEvent::InteractionStarted {
        player: OWNER_ENTITY,
        item: CRASH_ITEM,
    }
}

fn cancelled(counter: i64, to: CancelTo) -> WorldEvent {
    WorldEvent::InteractionCancelled {
        player: OWNER_ENTITY,
        counter,
        to,
    }
}

/// The begin of a dodge, an Other, of `counter`.
fn dodge(counter: i64) -> AbilityInput {
    let path = DODGE.into();
    AbilityInput::Other {
        counter,
        path,
        slot_type: Some(20),
    }
}

fn is_cancel(event: &WorldEvent) -> bool {
    matches!(event, WorldEvent::InteractionCancelled { .. })
}

fn is_start(event: &WorldEvent) -> bool {
    matches!(event, WorldEvent::InteractionStarted { .. })
}

/// The items whose start `events` tell `to`, in order.
fn starts(events: &[Outgoing], session: SessionId) -> Vec<u64> {
    to(events, session)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::InteractionStarted { item, .. } => Some(*item),
            _ => None,
        })
        .collect()
}

/// A made-up aim.
const AIM: Aim = Aim {
    direction: [0.0, 0.0, 1.0],
    target: [2.0, 0.0, 6.0],
};

fn is_stats(event: &WorldEvent) -> bool {
    matches!(event, WorldEvent::StatsChanged { player, .. } if *player == OWNER_ENTITY)
}

/// Whether `event` is the birth of the owner's summon's icicle: its release.
fn is_icicle(event: &WorldEvent) -> bool {
    matches!(event, WorldEvent::AbilityEntitySpawned(view)
        if view.caster == OWNER_ENTITY && view.prefab == prefab_key(CRASH_ICICLE))
}

/// Uses the summon once at 10 ms and ends it at 20 ms, then ticks to `until` ms: its cooldown
/// runs from the tick at 0.
fn crash_once(rig: &mut Rig, until: u64) {
    assert!(to(&rig.begin(10, CRASH_ITEM, 1, CRASH), VIEWER).contains(&&started()));
    rig.end(20, 1, CRASH);
    rig.ticks(40, until);
}

#[test]
fn a_begin_during_a_cooldown_that_ends_within_the_deadline_starts_the_tick_after_its_completion() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 480);
    // 0.14 s of the 0.62 left: queued, nothing sent.
    assert!(rig.begin(500, CRASH_ITEM, 2, CRASH).is_empty());
    assert_eq!(rig.interaction().queued_len(), 1);
    let ticks = rig.ticks(520, 680);
    for (millis, events) in &ticks {
        let completed = to(events, OWNER)
            .into_iter()
            .any(|event| matches!(event, WorldEvent::CooldownCompleted { .. }));
        let began = to(events, VIEWER).contains(&&started());
        // The queue runs before the cooldowns: the completion at 640, the start a tick later.
        assert_eq!(completed, *millis == 640, "{millis}");
        assert_eq!(began, *millis == 680, "{millis}");
        assert!(
            !events
                .iter()
                .any(|outgoing| matches!(outgoing.event, WorldEvent::InteractionCancelled { .. }))
        );
    }
    let running = rig.interaction().live().cloned().unwrap();
    assert_eq!((running.counter, running.start), (2, rig.at(680)));
    assert_eq!(rig.interaction().current(), 2);
}

#[test]
fn a_begin_0_3_s_before_its_cooldown_ends_is_refused_at_the_first_tick_after_its_deadline() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 320);
    // 0.30 s of the 0.62 left after the tick at 320: its deadline is 520, where it still waits.
    assert!(rig.begin(320, CRASH_ITEM, 2, CRASH).is_empty());
    for (millis, events) in rig.ticks(360, 680) {
        let refused = cancelled(2, CancelTo::Owner);
        assert_eq!(
            to(&events, OWNER).contains(&&refused),
            millis == 560,
            "{millis}"
        );
        assert!(
            !to(&events, VIEWER).contains(&&refused),
            "the owner's alone"
        );
        assert!(!to(&events, VIEWER).contains(&&started()), "{millis}");
    }
    assert_eq!(rig.interaction().queued_len(), 0);
    assert_eq!(rig.interaction().current(), 1);
}

#[test]
fn the_tenth_queued_entry_is_accepted_and_the_eleventh_refused() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 80);
    for counter in 2..=11 {
        assert!(rig.begin(100, CRASH_ITEM, counter, CRASH).is_empty());
    }
    assert_eq!(rig.interaction().queued_len(), QUEUE_HELD_LIMIT + 1);
    let refused = rig.begin(100, CRASH_ITEM, 12, CRASH);
    assert_eq!(
        refused,
        vec![Outgoing::new(OWNER, cancelled(12, CancelTo::Owner))]
    );
    assert_eq!(rig.interaction().queued_len(), QUEUE_HELD_LIMIT + 1);
}

#[test]
fn queued_ends_and_rpcs_count_towards_the_limit_of_the_queue() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 80);
    assert!(rig.begin(100, CRASH_ITEM, 2, CRASH).is_empty());
    assert!(rig.end(101, 2, CRASH).is_empty());
    for _ in 0..7 {
        assert!(rig.aim(102, 2, AIM).is_empty());
    }
    assert_eq!(rig.interaction().queued_len(), 9);
    // Nine held, one of them a begin: the next begin joins as the 10th entry.
    assert!(rig.begin(103, CRASH_ITEM, 3, CRASH).is_empty());
    assert_eq!(rig.interaction().queued_len(), 10);
    // Ten held, two of them begins: the next is refused.
    assert_eq!(
        rig.begin(104, CRASH_ITEM, 4, CRASH),
        vec![Outgoing::new(OWNER, cancelled(4, CancelTo::Owner))]
    );
    assert_eq!(rig.interaction().queued_len(), 10);
}

#[test]
fn a_begin_that_passes_its_check_waits_behind_a_queued_begin() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 480);
    assert!(rig.begin(500, CRASH_ITEM, 2, CRASH).is_empty());
    assert!(rig.end(505, 2, CRASH).is_empty());
    // The shooter costs nothing and has no cooldown, but the queue is not empty.
    assert!(rig.begin(510, SHARDS_ITEM, 3, SHARDS).is_empty());
    assert_eq!(rig.interaction().queued_len(), 3);
    for (millis, events) in rig.ticks(520, 640) {
        assert!(!events.iter().any(|o| is_start(&o.event)), "{millis}");
    }
    // The summon starts and ends, then the shooter starts, at the tick after the completion.
    let events = rig.tick(680);
    assert_eq!(starts(&events, VIEWER), vec![CRASH_ITEM, SHARDS_ITEM]);
    assert!(!events.iter().any(|o| is_cancel(&o.event)));
    assert_eq!(rig.interaction().live().map(|r| r.counter), Some(3));
    assert_eq!(rig.interaction().queued_len(), 0);
}

/// troved's Retier of a use whose begin is queued waits with it, so the shot behind both fires the
/// item it switched to (the neon ninja's D13).
#[test]
fn a_retier_behind_a_queued_begin_waits_with_it_and_its_shot_fires_the_new_item() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 480);
    assert!(rig.begin(500, CRASH_ITEM, 2, CRASH).is_empty());
    rig.end(505, 2, CRASH);
    rig.begin(510, SHARDS_ITEM, 3, SHARDS);
    let retier = AbilityInput::Retier {
        counter: 3,
        item: VOLLEY_ITEM,
        path: prefab_key(VOLLEY),
    };
    assert!(rig.input(512, retier).is_empty());
    assert!(rig.shot(515, 3).is_empty());
    // The shooter starts at the tick after the summon's completion, as the test above shows.
    rig.ticks(520, 640);
    let events = rig.tick(680);
    let fired: Vec<&str> = to(&events, VIEWER)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::BulletFired { prefab, .. } => Some(prefab.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(fired, [prefab_key(VOLLEY_BULLETS[0])]);
}

#[test]
fn a_begin_spelled_otherwise_is_held_by_its_abilitys_cooldown() {
    let mut rig = Rig::new(100.0);
    let spelled = " Prefabs/Abilities/Test/Crash.binfab";
    let began = rig.begin(10, CRASH_ITEM, 1, spelled);
    assert!(to(&began, VIEWER).contains(&&started()));
    let cooled = began
        .iter()
        .find_map(|outgoing| match &outgoing.event {
            WorldEvent::CooldownStarted { started, .. } => Some(started.path.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(cooled, CRASH);
    let running = rig.interaction().live().map(|r| r.path.clone());
    assert_eq!(running.as_deref(), Some(CRASH));
    let released = rig.end(15, 1, spelled);
    assert!(to(&released, VIEWER).into_iter().any(is_icicle));
    // 20 ms later, spelled another way: queued behind the cooldown, nothing spent.
    assert!(
        rig.begin(30, CRASH_ITEM, 2, "abilities/test/crash.binfab")
            .is_empty()
    );
    assert_eq!(rig.interaction().queued_len(), 1);
    let now = rig.at(30);
    assert_eq!(rig.player().energy(now).integer(), 88);
    let paths: Vec<String> = rig
        .player()
        .cooldowns()
        .iter()
        .map(|(path, _)| path.to_owned())
        .collect();
    assert_eq!(paths, [CRASH]);
}

#[test]
fn a_retried_begin_cancels_the_live_interaction_with_its_old_counter_to_every_viewer() {
    let mut rig = Rig::new(100.0);
    rig.begin(10, CRASH_ITEM, 1, CRASH);
    rig.end(20, 1, CRASH);
    let shards = rig.begin(30, SHARDS_ITEM, 2, SHARDS);
    rig.tick(40);
    let shooting = WorldEvent::InteractionStarted {
        player: OWNER_ENTITY,
        item: SHARDS_ITEM,
    };
    assert_eq!(shards, vec![Outgoing::new(VIEWER, shooting)]);
    // The summon cools down: its begin waits, and the shots go on until the next tick.
    assert!(rig.begin(50, CRASH_ITEM, 3, CRASH).is_empty());
    assert_eq!(rig.interaction().live().map(|r| r.counter), Some(2));
    let mut cancels = Vec::new();
    for (millis, events) in rig.ticks(80, 280) {
        for outgoing in events {
            if let WorldEvent::InteractionCancelled { counter, to, .. } = outgoing.event {
                cancels.push((millis, outgoing.to, counter, to));
            }
        }
    }
    // At the first tick, the old counter to every viewer, though the retried begin then
    // fails; at the first tick past its deadline (250), 280, the begin's own to the owner.
    assert_eq!(
        cancels,
        vec![
            (80, OWNER, 2, CancelTo::Viewers),
            (80, VIEWER, 2, CancelTo::Viewers),
            (280, OWNER, 3, CancelTo::Owner),
        ]
    );
    assert!(rig.interaction().running().is_none());
}

#[test]
fn an_other_interrupts_a_live_summon_without_its_release() {
    let mut rig = Rig::new(100.0);
    let began = rig.begin(10, CRASH_ITEM, 1, CRASH);
    assert!(to(&began, VIEWER).into_iter().any(is_stats), "the slow");
    let keys: Vec<u64> = rig.player().stats.modifiers().keys().copied().collect();
    let cast: Vec<u64> = keys
        .into_iter()
        .filter(|key| rig.player().stats.source_of(*key) == Some(Source::Cast(CRASH_ITEM)))
        .collect();
    assert_eq!(cast.len(), 1);
    let aim = AbilityInput::Aim {
        counter: 1,
        direction: [1.0, 0.0, 0.0],
        target: [4.0, 0.0, 1.0],
    };
    assert!(rig.input(15, aim).is_empty(), "the authority relays no aim");
    let other = rig.input(20, dodge(2));
    // The interrupt sends nothing but the slow's removal.
    for session in [OWNER, VIEWER] {
        let events = to(&other, session);
        assert_eq!(events.len(), 1);
        let WorldEvent::StatsChanged { change, .. } = events[0] else {
            panic!("{events:?}");
        };
        assert_eq!(change.removed, cast);
    }
    assert_eq!(rig.interaction().current(), 2);
    assert!(rig.interaction().running().is_none());
    // Its end comes with a stale counter now: no icicle, no end to the others.
    assert!(rig.end(30, 1, CRASH).is_empty());
    let sheet = &rig.player().stats;
    assert!(
        sheet
            .modifiers()
            .keys()
            .all(|key| sheet.source_of(*key) != Some(Source::Cast(CRASH_ITEM)))
    );
}

#[test]
fn an_other_clears_the_queue_with_a_cancel_to_the_owner_for_each_queued_begin() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 480);
    assert!(rig.begin(500, CRASH_ITEM, 2, CRASH).is_empty());
    assert!(rig.end(505, 2, CRASH).is_empty());
    assert!(rig.aim(506, 2, AIM).is_empty());
    assert_eq!(rig.interaction().queued_len(), 3);
    let other = rig.input(510, dodge(3));
    assert_eq!(
        other,
        vec![Outgoing::new(OWNER, cancelled(2, CancelTo::Owner))]
    );
    assert_eq!(rig.interaction().queued_len(), 0);
    assert_eq!(rig.interaction().current(), 3);
    assert!(rig.interaction().running().is_none());
    // None of them runs later, and nothing is released.
    for (millis, events) in rig.ticks(520, 720) {
        let ran = |o: &Outgoing| is_start(&o.event) || is_icicle(&o.event);
        assert!(!events.iter().any(ran), "{millis}");
    }
}

#[test]
fn a_begin_the_engine_does_not_run_is_an_other() {
    let mut rig = Rig::new(100.0);
    rig.begin(10, CRASH_ITEM, 1, CRASH);
    let roll = rig.begin(20, ROLL_ITEM, 2, ROLL);
    assert!(
        !roll
            .iter()
            .any(|outgoing| matches!(outgoing.event, WorldEvent::InteractionStarted { .. })),
        "today's path relays its begin"
    );
    assert!(roll.iter().all(|outgoing| is_stats(&outgoing.event)));
    let unknown = rig.begin(30, 9_999, 3, "abilities/test/unknown");
    assert!(unknown.is_empty());
    assert_eq!(rig.interaction().current(), 3);
    assert!(rig.interaction().running().is_none());
    // A summon whose f13 is neither 0 nor 1: engine-ready, but the engine begins none.
    let hold = rig.begin(40, HOLD_ITEM, 4, HOLD);
    assert!(hold.is_empty(), "no start, no spend, no cooldown: {hold:?}");
    assert_eq!(rig.interaction().current(), 4);
    assert!(rig.interaction().running().is_none());
}

#[test]
fn a_begin_while_the_client_loads_the_world_starts() {
    let mut rig = Rig::new(100.0);
    rig.player().loading = true;
    let began = rig.begin(10, CRASH_ITEM, 1, CRASH);
    assert!(to(&began, VIEWER).contains(&&started()));
}

#[test]
fn the_owners_death_ends_its_interaction_and_clears_its_queue() {
    let mut rig = Rig::new(100.0);
    rig.begin(10, CRASH_ITEM, 1, CRASH);
    // A second summon waits for the cooldown.
    assert!(rig.begin(20, CRASH_ITEM, 2, CRASH).is_empty());
    // The viewer's lethal hits in a PvP hub, a save and, a hit window on, a death; their events
    // are the strikes' own.
    let admin = Actor::Admin { uid: 1000, pid: 1 };
    rig.registry
        .set_pvp(&mut rig.store, admin, rig.hub, true, None)
        .unwrap();
    let lethal = DamageInfo {
        flat: 1_000_000,
        ..DamageInfo::DEFAULT
    };
    let now = rig.at(30);
    let window = crate::data::Data::builtin().tuning().combat.hit_window;
    for at in [now - window, now] {
        rig.registry
            .strike(VIEWER, Strike::Ability, Some(&lethal), at, &|_| true)
            .unwrap();
    }
    let events = rig.tick(40);
    // The slow goes to every player and the queued begin's cancel to the owner (ours); no end,
    // no summon, no cancel of the live one.
    let cancels: Vec<&Outgoing> = events.iter().filter(|o| is_cancel(&o.event)).collect();
    assert_eq!(
        cancels,
        [&Outgoing::new(OWNER, cancelled(2, CancelTo::Owner))]
    );
    assert!(events.iter().any(|outgoing| is_stats(&outgoing.event)));
    assert!(
        events
            .iter()
            .all(|outgoing| is_stats(&outgoing.event) || is_cancel(&outgoing.event))
    );
    assert!(rig.interaction().running().is_none());
    assert_eq!(rig.interaction().queued_len(), 0);
    assert!(rig.end(50, 1, CRASH).is_empty());
    // Dead, nothing begins: the begin is queued, and cleared at the next tick with its cancel.
    assert!(rig.begin(60, SHARDS_ITEM, 3, SHARDS).is_empty());
    assert!(rig.interaction().running().is_none());
    assert_eq!(
        rig.tick(80),
        vec![Outgoing::new(OWNER, cancelled(3, CancelTo::Owner))]
    );
    assert_eq!(rig.interaction().queued_len(), 0);
}

#[test]
fn shots_with_a_stale_counter_are_dropped_and_still_draw() {
    let mut rig = Rig::new(100.0);
    let mut client = Prediction::new(OWNER_ENTITY.0);
    rig.begin(10, SHARDS_ITEM, 1, SHARDS);
    let shot = rig.shot(20, 1);
    let first = client.next_u64();
    // The shot is handed off at once: its bullet to the owner and the viewer, carrying its draw.
    assert_eq!(shot.len(), 2, "{shot:?}");
    assert!(shot.iter().all(|out| matches!(
        out.event,
        WorldEvent::BulletFired { owner, draw, .. } if owner == OWNER_ENTITY && draw == first
    )));
    rig.input(30, dodge(2));
    // To an empty queue with a stale counter: queued, then dropped at the next tick, its draw
    // taken as the client took one for it.
    rig.shot(35, 1);
    client.next_u64();
    assert_eq!(rig.interaction().queued_len(), 1);
    rig.tick(40);
    assert_eq!(rig.interaction().queued_len(), 0);
    // An RPC without a counter goes nowhere either, and draws too.
    rig.shot(45, 0);
    client.next_u64();
    assert_eq!(rig.interaction().queued_len(), 0);
    // The client's fourth shot, of a new loop past the bullets' rate cap, fires with the
    // client's fourth draw.
    rig.begin(150, SHARDS_ITEM, 3, SHARDS);
    rig.shot(155, 3);
    assert_eq!(rig.fired(), [first, client.next_u64()]);
}

#[test]
fn a_shot_behind_a_begin_dropped_past_its_deadline_goes_with_it_and_still_draws() {
    let mut rig = Rig::new(100.0);
    let mut client = Prediction::new(OWNER_ENTITY.0);
    crash_once(&mut rig, 320);
    assert!(rig.begin(320, CRASH_ITEM, 2, CRASH).is_empty());
    // The RPCs behind a begin go with it by counter alone (module docs). With its counter never
    // current, the head's stale drop would take this one in the same pass too: what the drop
    // decides alone is the next test's.
    assert!(rig.shot(330, 2).is_empty());
    client.next_u64();
    assert_eq!(rig.interaction().queued_len(), 2);
    let cancels: Vec<(u64, Vec<Outgoing>)> = rig
        .ticks(360, 560)
        .into_iter()
        .filter(|(_, events)| !events.is_empty())
        .collect();
    assert_eq!(
        cancels,
        [(
            560,
            vec![Outgoing::new(OWNER, cancelled(2, CancelTo::Owner))]
        )]
    );
    assert_eq!(rig.interaction().queued_len(), 0);
    assert!(rig.fired().is_empty());
    // The client's second shot fires with the client's second draw.
    rig.begin(570, SHARDS_ITEM, 3, SHARDS);
    rig.shot(580, 3);
    assert_eq!(rig.fired(), [client.next_u64()]);
}

#[test]
fn a_shot_after_its_loops_end_still_fires_with_its_counter() {
    let mut rig = Rig::new(100.0);
    rig.begin(10, SHARDS_ITEM, 1, SHARDS);
    rig.shot(20, 1);
    let ended = rig.end(30, 1, SHARDS);
    let end = WorldEvent::InteractionEnded {
        player: OWNER_ENTITY,
    };
    assert_eq!(ended, vec![Outgoing::new(VIEWER, end)]);
    assert!(rig.interaction().live().is_none());
    // After the bullets' rate cap.
    rig.shot(130, 1);
    let mut client = Prediction::new(OWNER_ENTITY.0);
    assert_eq!(rig.fired(), [client.next_u64(), client.next_u64()]);
    // A second end of it sends nothing.
    assert!(rig.end(136, 1, SHARDS).is_empty());
}

#[test]
fn an_end_behind_its_queued_begin_waits_with_it_and_runs_after_it() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 480);
    assert!(rig.begin(500, CRASH_ITEM, 2, CRASH).is_empty());
    assert!(rig.end(505, 2, CRASH).is_empty());
    // An aim after its end is queued before it.
    assert!(rig.aim(510, 2, AIM).is_empty());
    let kinds: Vec<&str> = rig
        .interaction()
        .queued()
        .map(|queued| match queued {
            Queued::Begin { .. } => "begin",
            Queued::Rpc { .. } => "rpc",
            Queued::End { .. } => "end",
        })
        .collect();
    assert_eq!(kinds, ["begin", "rpc", "end"]);
    for (millis, events) in rig.ticks(520, 640) {
        assert!(!to(&events, VIEWER).contains(&&started()), "{millis}");
    }
    let events = rig.tick(680);
    let viewer = to(&events, VIEWER);
    let ended = WorldEvent::InteractionEnded {
        player: OWNER_ENTITY,
    };
    assert_eq!(viewer.len(), 5, "{viewer:?}");
    assert_eq!(viewer[0], &started());
    assert!(is_stats(viewer[1]), "the slow on");
    assert_eq!(viewer[2], &ended);
    assert!(is_stats(viewer[3]), "the slow off");
    let WorldEvent::AbilityEntitySpawned(icicle) = viewer[4] else {
        panic!("{viewer:?}");
    };
    assert_eq!(icicle.prefab, prefab_key(CRASH_ICICLE), "its release");
    // The queued aim reached it: the icicle stands off the owner's feet, which no aim leaves.
    let feet = rig.player().position.to_array();
    let out = (icicle.position[0] - feet[0]).hypot(icicle.position[2] - feet[2]);
    assert!(out >= 1.0 - 1e-3, "{icicle:?}");
    assert_eq!(rig.interaction().queued_len(), 0);
}

#[test]
fn an_end_with_a_stale_counter_at_the_head_is_dropped_at_once() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 320);
    assert!(rig.begin(320, CRASH_ITEM, 2, CRASH).is_empty());
    // Its own deadline would be 600; it comes to the head at 560, when its begin goes past its
    // deadline of 520, and goes at once, stale.
    assert!(rig.end(400, 2, CRASH).is_empty());
    rig.ticks(360, 520);
    assert_eq!(rig.interaction().queued_len(), 2);
    let events = rig.tick(560);
    assert_eq!(
        events,
        vec![Outgoing::new(OWNER, cancelled(2, CancelTo::Owner))]
    );
    assert_eq!(rig.interaction().queued_len(), 0);
}

#[test]
fn a_resync_seeds_the_generator_anew_so_that_the_next_draw_is_a_fresh_generators() {
    let mut rig = Rig::new(100.0);
    rig.begin(10, SHARDS_ITEM, 1, SHARDS);
    rig.shot(20, 1);
    let seed = 0x5EED_0F7E_5700;
    assert!(rig.input(25, AbilityInput::Resync { seed }).is_empty());
    // After the bullets' rate cap.
    rig.shot(130, 1);
    let before = Prediction::new(OWNER_ENTITY.0).next_u64();
    let after = Prediction::new(seed).next_u64();
    assert_eq!(rig.fired(), [before, after]);
}

#[test]
fn a_resync_after_a_queued_shot_leaves_that_shot_the_draw_before_it() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 480);
    assert!(rig.begin(500, CRASH_ITEM, 2, CRASH).is_empty());
    assert!(rig.end(505, 2, CRASH).is_empty());
    assert!(rig.begin(510, SHARDS_ITEM, 3, SHARDS).is_empty());
    assert!(rig.shot(515, 3).is_empty());
    let seed = 0x5EED_0F7E_5700;
    assert!(rig.input(517, AbilityInput::Resync { seed }).is_empty());
    assert_eq!(rig.interaction().queued_len(), 4);
    rig.ticks(520, 680);
    // At 680 the summon starts and ends, the shooter starts, and the queued shot fires with the
    // draw it took before the resync, as the client's did: its bullet in the tick's events,
    // handed off after the queue's run.
    let before = Prediction::new(OWNER_ENTITY.0).next_u64();
    assert_eq!(rig.fired(), [before]);
    rig.shot(790, 3);
    let after = Prediction::new(seed).next_u64();
    assert_eq!(rig.fired(), [before, after]);
}

#[test]
fn energy_is_told_to_the_owner_only_when_its_whole_number_changes() {
    let mut rig = Rig::new(100.0);
    let energy_sets = |events: &[Outgoing]| -> Vec<(SessionId, i32)> {
        events
            .iter()
            .filter_map(|outgoing| match outgoing.event {
                WorldEvent::EnergySet { energy, .. } => Some((outgoing.to, energy)),
                _ => None,
            })
            .collect()
    };
    // A shooter and its shots that cost nothing, a self-cast of 0: no set.
    assert!(energy_sets(&rig.begin(10, SHARDS_ITEM, 1, SHARDS)).is_empty());
    assert!(energy_sets(&rig.shot(15, 1)).is_empty());
    let still = rig.begin(20, STILL_ITEM, 2, STILL);
    assert!(energy_sets(&still).is_empty());
    assert!(
        still
            .iter()
            .all(|outgoing| !matches!(outgoing.event, WorldEvent::CooldownStarted { .. })),
        "a cooldown of 0 starts nothing"
    );
    // The summon's 12, to the owner alone.
    assert_eq!(
        energy_sets(&rig.begin(30, CRASH_ITEM, 3, CRASH)),
        vec![(OWNER, 88)]
    );
    let now = rig.at(40);
    assert_eq!(rig.player().energy(now).integer(), 88);
}

/// The Solarion's step SO4: a player at 50 of 100 energy holds a trigger of a share at or below 0
/// with a cooldown of 3 s and one at or above a half. A spend to −10 fires the first at the next
/// tick; a heal's set to −20 a second later is within its cooldown; one to −15 at 4.1 s fires it
/// again. A heal from 40 to 60 fires the second, and regeneration from −1 across 0 fires neither.
#[test]
fn a_set_of_energy_fires_its_share_triggers_and_regeneration_does_not() {
    let mut rig = Rig::new(100.0);
    rig.put_on_owner(5, DUSK, None);
    rig.put_on_owner(5, NOON, None);
    let set = |rig: &mut Rig, millis, value| {
        let now = rig.at(millis);
        let player = rig.player();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(value, stats);
    };
    set(&mut rig, 10, 50);
    let mut marks = Vec::new();
    for ms in (40..=10_000).step_by(20) {
        let events = match ms {
            _ if ms % 40 == 0 => rig.tick(ms),
            100 => rig.begin(ms, SUN_ITEM, 1, SUN),
            1_100 | 4_100 | 4_300 => {
                let heal = match ms {
                    1_100 => SAP,
                    4_100 => SIP,
                    _ => {
                        set(&mut rig, ms, 40);
                        GULP
                    }
                };
                let now = rig.at(ms);
                let instance = rig.registry.instance_mut(rig.hub).unwrap();
                let who = (OWNER_ENTITY, OWNER_ENTITY, None);
                instance.sim.apply(who, heal, Via::Applier, now).events
            }
            7_500 => {
                set(&mut rig, ms, -1);
                let regen = Modifier {
                    stat: ENERGY_REGEN as i64,
                    op: op::ADD,
                    amount: 100.0,
                    ..slow()
                };
                let _ = (rig.player().stats).set(crate::stats::Source::Class, vec![regen]);
                Vec::new()
            }
            _ => Vec::new(),
        };
        marks.extend(
            to(&events, OWNER)
                .into_iter()
                .filter_map(|event| match event {
                    WorldEvent::EffectAdded { prefab, .. } if prefab.ends_with("_mark") => {
                        Some((ms, prefab.clone()))
                    }
                    _ => None,
                }),
        );
    }
    let now = rig.at(10_000);
    assert!(rig.player().energy(now).integer() >= 20, "it regenerated");
    let mark = |ms, path: &str| (ms, prefab_key(path));
    let want = [
        mark(120, DUSK_MARK),
        mark(4_120, DUSK_MARK),
        mark(4_320, NOON_MARK),
    ];
    assert_eq!(marks, want);
}

/// The Lunar Lancer's step LL1. A worn energy set (0x7D8, 0 at its start and its end) takes the
/// owner's 100 to 0, told once; its end at 0 tells nothing; worn again at 40 it tells 0. At 60 a
/// class switch takes it off and tells no energy. Worn at 0 beside a trigger of a share at or below
/// 0, its start, untold, fires the trigger at the next tick. A leap of cost −13 with f18 gives 13
/// at 0 and stops at 100 from 95; without f18 it gives nothing, at 0 or at 10.
#[test]
fn an_energy_set_sets_at_its_start_and_end_but_not_at_a_switch_and_a_leap_with_f18_gains() {
    let mut rig = Rig::new(100.0);
    let sets = |events: &[Outgoing]| -> Vec<i32> {
        (to(events, OWNER).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EnergySet { energy, .. } => Some(*energy),
                _ => None,
            })
            .collect()
    };
    let set = |rig: &mut Rig, millis, value| {
        let now = rig.at(millis);
        let player = rig.player();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(value, stats);
    };
    let moon = || vec![(MOON_ITEM, MOON.to_owned())];
    let worn = rig.registry.wear(OWNER, moon(), Vec::new(), rig.at(10));
    assert_eq!(sets(&worn), [0]);
    assert!(
        to(&worn, VIEWER)
            .iter()
            .all(|e| !matches!(e, WorldEvent::EnergySet { .. }))
    );
    assert!(sets(&rig.registry.wear(OWNER, Vec::new(), Vec::new(), rig.at(20))).is_empty());
    set(&mut rig, 30, 40);
    assert_eq!(
        sets(&rig.registry.wear(OWNER, moon(), Vec::new(), rig.at(30))),
        [0]
    );
    set(&mut rig, 40, 60);
    let mut switch = switch_to_mage(&mut rig);
    switch.extend(
        rig.registry
            .switch_wear(OWNER, Vec::new(), Vec::new(), rig.at(40)),
    );
    assert!(sets(&switch).is_empty() && !rig.held().contains(&prefab_key(MOON_SET)));
    let now = rig.at(40);
    assert_eq!(rig.player().energy(now).integer(), 60);
    // Its start at 0 changes nothing and is heard all the same.
    rig.put_on_owner(50, DUSK, None);
    set(&mut rig, 50, 0);
    assert!(sets(&rig.registry.wear(OWNER, moon(), Vec::new(), rig.at(60))).is_empty());
    let marked = to(&rig.tick(80), OWNER).into_iter().any(|event| {
        matches!(event, WorldEvent::EffectAdded { prefab, .. } if *prefab == prefab_key(DUSK_MARK))
    });
    assert!(marked);
    // The leaps, each begun and ended.
    let leap = |rig: &mut Rig, millis, energy, (item, path): (u64, &str)| {
        set(rig, millis, energy);
        let counter = i64::try_from(millis).unwrap();
        let gained = sets(&rig.begin(millis, item, counter, path));
        rig.end(millis + 10, counter, path);
        gained
    };
    assert_eq!(leap(&mut rig, 100, 0, (LEAP_ITEM, LEAP)), [13]);
    assert_eq!(leap(&mut rig, 200, 95, (LEAP_ITEM, LEAP)), [100]);
    assert!(leap(&mut rig, 300, 0, (SOFT_LEAP_ITEM, SOFT_LEAP)).is_empty());
    assert!(leap(&mut rig, 400, 10, (SOFT_LEAP_ITEM, SOFT_LEAP)).is_empty());
    let now = rig.at(500);
    assert_eq!(rig.player().energy(now).integer(), 10);
}

/// The Lunar Lancer's step LL2. A picker whose own 0x1DE asks for 99 % energy is refused at 98, a
/// cancel to the owner, and plays at 99. A worn timer gated on adventure mode puts on its gated
/// spawner, whose energy VFX is told once: the refreshes of the next 2 s are not. Build mode ends
/// the spawner and the VFX, told, the timer kept; back in adventure mode the VFX comes again within
/// a period and a tick.
#[test]
fn an_items_own_requirement_holds_its_begin_and_the_quick_slot_mode_gates_what_was_applied() {
    let mut rig = Rig::new(100.0);
    let set = |rig: &mut Rig, millis, value| {
        let now = rig.at(millis);
        let player = rig.player();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(value, stats);
    };
    let pick = |counter| AbilityInput::Picked {
        item: BRAND_ITEM,
        counter,
        path: BRAND.into(),
        hit: ShotHit::Full,
        picker: PickedBy {
            item: KEEN_ITEM,
            path: prefab_key(KEEN),
            fuel: None,
        },
    };
    let (worn, bar) = (vec![(GLOW_ITEM, GLOW.to_owned())], vec![prefab_key(KEEN)]);
    rig.registry.wear(OWNER, worn, bar, rig.at(10));
    set(&mut rig, 20, 98);
    assert!(starts(&rig.input(20, pick(1)), VIEWER).is_empty());
    let cancel = cancelled(1, CancelTo::Owner);
    let mut ticks = rig.ticks(40, 280).into_iter();
    assert!(ticks.any(|(_, events)| to(&events, OWNER).contains(&&cancel)));
    set(&mut rig, 300, 99);
    assert_eq!(starts(&rig.input(300, pick(2)), VIEWER), [KEEN_ITEM]);
    // The VFX, by tick.
    let vfx = |events: &[Outgoing]| -> Vec<&'static str> {
        (to(events, VIEWER).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EffectAdded { prefab, .. } if *prefab == prefab_key(GLOW_VFX) => {
                    Some("added")
                }
                WorldEvent::EffectRefreshed { .. } => Some("refreshed"),
                WorldEvent::EffectRemoved { .. } => Some("removed"),
                _ => None,
            })
            .collect()
    };
    let told = |rig: &mut Rig, from, to| -> Vec<(u64, &'static str)> {
        let ticks = rig.ticks(from, to).into_iter();
        ticks
            .flat_map(|(millis, events)| vfx(&events).into_iter().map(move |told| (millis, told)))
            .collect()
    };
    assert_eq!(told(&mut rig, 320, 2_520), [(520, "added")]);
    let held = |rig: &Rig| {
        [GLOW_TIMER, GLOW_SPAWNER, GLOW_VFX].map(|path| rig.held().contains(&prefab_key(path)))
    };
    assert_eq!(held(&rig), [true; 3]);
    assert_eq!(vfx(&rig.input(2_530, AbilityInput::Mode(1))), ["removed"]);
    assert!(told(&mut rig, 2_560, 3_560).is_empty());
    assert_eq!(held(&rig), [true, false, false]);
    assert!(vfx(&rig.input(3_570, AbilityInput::Mode(0))).is_empty());
    let back = told(&mut rig, 3_600, 4_200);
    assert!(
        matches!(back[..], [(at, "added")] if at <= 3_570 + 500 + 40),
        "{back:?}"
    );
}

#[test]
fn a_self_casts_cost_and_cooldown_pass_through_its_named_modifiers() {
    let mut rig = Rig::new(100.0);
    let events = rig.begin(10, WARD_ITEM, 1, WARD);
    let owner = to(&events, OWNER);
    // 44 less 4 of 100.
    assert!(owner.contains(&&WorldEvent::EnergySet {
        player: OWNER_ENTITY,
        energy: 60,
    }));
    let started = owner
        .iter()
        .find_map(|event| match event {
            WorldEvent::CooldownStarted { started, .. } => Some(started.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(started.path, WARD);
    // 20 halved, with its strings and two charges, one spent.
    let cooldown = started.cooldown;
    assert!((cooldown.duration - 10.0).abs() < 1e-9);
    assert!((cooldown.remaining - 10.0).abs() < 1e-9);
    assert_eq!((cooldown.charges, cooldown.maximum), (1, 2));
    assert_eq!(cooldown.vfx, "$VFX_TEST_READY");
    assert_eq!(cooldown.sound, "$SFX_TEST_READY");
    assert!(!to(&events, VIEWER).iter().any(|event| matches!(
        event,
        WorldEvent::EnergySet { .. } | WorldEvent::CooldownStarted { .. }
    )));
    // No finder and f9 false: its effect is on the caster.
    assert_eq!(rig.held(), [prefab_key(WARD_EFFECT)]);
    // A charge left: a second ward begins at once, and refreshes the first's effect.
    let again = rig.begin(20, WARD_ITEM, 2, WARD);
    assert!(to(&again, OWNER).contains(&&WorldEvent::EnergySet {
        player: OWNER_ENTITY,
        energy: 20,
    }));
    assert!(
        to(&again, VIEWER)
            .iter()
            .any(|event| matches!(event, WorldEvent::EffectRefreshed { .. }))
    );
    assert_eq!(rig.interaction().live().map(|r| r.counter), Some(2));
    assert_eq!(rig.held(), [prefab_key(WARD_EFFECT)]);
}

#[test]
fn a_cooldowns_completion_comes_at_the_tick_where_stat_18_makes_it_due() {
    for (speed, due) in [(200.0, 320), (100.0, 640)] {
        let mut rig = Rig::new(speed);
        rig.begin(10, CRASH_ITEM, 1, CRASH);
        rig.end(20, 1, CRASH);
        let completed: Vec<(u64, SessionId, crate::cooldowns::Completion)> = rig
            .ticks(40, 800)
            .into_iter()
            .flat_map(|(millis, events)| {
                events
                    .into_iter()
                    .filter_map(move |outgoing| match outgoing.event {
                        WorldEvent::CooldownCompleted { completion, .. } => {
                            Some((millis, outgoing.to, completion))
                        }
                        _ => None,
                    })
            })
            .collect();
        let completion = crate::cooldowns::Completion {
            path: CRASH.into(),
            vfx: String::new(),
            sound: String::new(),
        };
        assert_eq!(
            completed,
            vec![(due, OWNER, completion)],
            "stat 18 at {speed}"
        );
    }
}

/// The owner switches to the made-up mage: what the switch tells whom.
fn switch_to_mage(rig: &mut Rig) -> Vec<Outgoing> {
    let mage = rig
        .registry
        .content()
        .classes
        .by_key("testmage")
        .unwrap()
        .id;
    rig.registry
        .switch_class(&mut rig.store, OWNER, mage)
        .unwrap()
}

#[test]
fn a_class_switch_drops_the_interaction_and_its_cast_modifiers() {
    let mut rig = Rig::new(100.0);
    rig.begin(10, CRASH_ITEM, 1, CRASH);
    assert!(rig.begin(20, CRASH_ITEM, 2, CRASH).is_empty());
    let cast: Vec<u64> = {
        let sheet = &rig.player().stats;
        sheet
            .modifiers()
            .keys()
            .copied()
            .filter(|key| sheet.source_of(*key) == Some(Source::Cast(CRASH_ITEM)))
            .collect()
    };
    assert_eq!(cast.len(), 1);
    let events = switch_to_mage(&mut rig);
    assert!(
        !events
            .iter()
            .any(|outgoing| matches!(outgoing.event, WorldEvent::InteractionCancelled { .. }))
    );
    // The cast slow's removal, to the owner and to the viewer.
    for session in [OWNER, VIEWER] {
        let removed = to(&events, session).into_iter().any(|event| {
            matches!(event, WorldEvent::StatsChanged { player, change }
                if *player == OWNER_ENTITY && change.removed == cast)
        });
        assert!(removed, "{session}: {events:?}");
    }
    assert!(rig.interaction().running().is_none());
    assert_eq!(rig.interaction().queued_len(), 0);
    let sheet = &rig.player().stats;
    assert!(
        sheet
            .modifiers()
            .keys()
            .all(|key| sheet.source_of(*key) != Some(Source::Cast(CRASH_ITEM)))
    );
}

#[test]
fn a_class_switch_ends_the_effects_of_the_items_it_began_with_their_removals() {
    let mut rig = Rig::new(100.0);
    // The ward's effect has its item as its source (f20 true), the brand's its item as its
    // caster with the source 0 (f20 false).
    rig.begin(10, WARD_ITEM, 1, WARD);
    rig.begin(15, BRAND_ITEM, 2, BRAND);
    let ends: Vec<EntityId> = rig
        .registry
        .instance(rig.hub)
        .unwrap()
        .effects()
        .on(OWNER_ENTITY)
        .map(|effect| effect.id)
        .collect();
    assert_eq!(ends.len(), 2);
    // An effect from no item of the bar stays.
    rig.put_on_owner(20, GUARD_EFFECT, None);
    assert_eq!(
        rig.interaction().items().collect::<Vec<_>>(),
        [WARD_ITEM, BRAND_ITEM]
    );
    let events = switch_to_mage(&mut rig);
    for session in [OWNER, VIEWER] {
        for &effect in &ends {
            assert!(
                to(&events, session).contains(&&WorldEvent::EffectRemoved {
                    holder: OWNER_ENTITY,
                    effect,
                    map: EffectMap::F1,
                }),
                "{session} {effect}: {events:?}"
            );
        }
    }
    assert_eq!(rig.held(), [prefab_key(GUARD_EFFECT)]);
    assert_eq!(rig.interaction().items().count(), 0);
}

#[test]
fn a_class_switch_completes_whats_pending_and_starts_the_bar_at_four_seconds_or_more() {
    let mut rig = Rig::new(100.0);
    rig.begin(10, GUARD_ITEM, 1, GUARD);
    switch_to_mage(&mut rig);
    // The ward's 20 s halved by its `cooldown`, a path the table lacks, and the summon's 0.62 s.
    let slots = [WARD, "abilities/test/missing", CRASH].map(String::from);
    let events = rig.registry.switch_cooldowns(OWNER, &slots);
    assert!(events.iter().all(|outgoing| outgoing.to == OWNER));
    let started = |path: &str, seconds: f64| WorldEvent::CooldownStarted {
        player: OWNER_ENTITY,
        started: crate::cooldowns::Started {
            path: path.into(),
            cooldown: crate::cooldowns::Cooldown {
                duration: seconds,
                remaining: seconds,
                charges: 0,
                maximum: 1,
                vfx: String::new(),
                sound: String::new(),
                no_reduction: false,
            },
            made: true,
        },
    };
    let completed = WorldEvent::CooldownCompleted {
        player: OWNER_ENTITY,
        completion: crate::cooldowns::Completion {
            path: GUARD.into(),
            vfx: String::new(),
            sound: String::new(),
        },
    };
    // The guard's pending cooldown completes with empty strings, then each slot in order starts
    // with one charge at its own cooldown or 4 s.
    let got: Vec<WorldEvent> = events.into_iter().map(|outgoing| outgoing.event).collect();
    assert_eq!(got, [completed, started(WARD, 10.0), started(CRASH, 4.0)]);
}

#[test]
fn worn_item_effects_come_back_at_the_respawn() {
    let mut rig = Rig::new(100.0);
    // What `events` tell `session` of the owner's effects, in order: each add, a charm's in map f1
    // with no source and no caster (team 0), by its id and `true`; each removal by its id and
    // `false`.
    let changes = |events: &[Outgoing], session: SessionId| -> Vec<(EntityId, bool)> {
        to(events, session)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::EffectAdded {
                    holder: OWNER_ENTITY,
                    caster: crate::effects::NO_CASTER,
                    team: 0,
                    from: crate::effects::NO_CASTER,
                    source: None,
                    map: EffectMap::F1,
                    transient: true,
                    effect,
                    prefab,
                    ..
                } => {
                    assert_eq!(*prefab, prefab_key(CHARM_EFFECT));
                    Some((*effect, true))
                }
                WorldEvent::EffectRemoved {
                    holder: OWNER_ENTITY,
                    effect,
                    map: EffectMap::F1,
                } => Some((*effect, false)),
                WorldEvent::EffectAdded { .. } | WorldEvent::EffectRemoved { .. } => {
                    panic!("{event:?}")
                }
                _ => None,
            })
            .collect()
    };
    // Worn, each charm puts on its own copy of the effect; the ward, a self-cast, puts nothing on.
    let worn = vec![
        (CHARM_ITEM, CHARM.to_owned()),
        (SECOND_CHARM_ITEM, CHARM.to_owned()),
        (WARD_ITEM, WARD.to_owned()),
    ];
    let events = rig
        .registry
        .wear(OWNER, worn.clone(), Vec::new(), rig.at(10));
    let added = changes(&events, OWNER);
    let [(on, true), (second, true)] = added[..] else {
        panic!("{events:?}")
    };
    assert_eq!(changes(&events, VIEWER), added);
    assert!(
        rig.registry
            .wear(OWNER, worn, Vec::new(), rig.at(20))
            .is_empty()
    );
    // The viewer's lethal hits in a PvP hub, a save and, a hit window on, a death; the death's
    // tick removes them.
    let admin = Actor::Admin { uid: 1000, pid: 1 };
    rig.registry
        .set_pvp(&mut rig.store, admin, rig.hub, true, None)
        .unwrap();
    let lethal = DamageInfo {
        flat: 1_000_000,
        ..DamageInfo::DEFAULT
    };
    let now = rig.at(30);
    let window = crate::data::Data::builtin().tuning().combat.hit_window;
    for at in [now - window, now] {
        rig.registry
            .strike(VIEWER, Strike::Ability, Some(&lethal), at, &|_| true)
            .unwrap();
    }
    let died = rig.tick(40);
    for session in [OWNER, VIEWER] {
        assert_eq!(
            changes(&died, session),
            [(on, false), (second, false)],
            "{session}"
        );
    }
    // The respawn, once allowed, puts them on again after the respawn's own event.
    rig.tick(3_040);
    let back = rig.registry.respawn(OWNER, rig.at(3_050)).unwrap();
    assert!(matches!(
        to(&back, OWNER)[0],
        WorldEvent::PlayerRespawned { .. }
    ));
    let added = changes(&back, OWNER);
    let [(again, true), (_, true)] = added[..] else {
        panic!("{back:?}")
    };
    assert_eq!(changes(&back, VIEWER), added);
    // A list without the first charm ends the copy it put on, by its id; the second's stays.
    let other = vec![
        (SECOND_CHARM_ITEM, CHARM.to_owned()),
        (WARD_ITEM, WARD.to_owned()),
    ];
    let events = rig.registry.wear(OWNER, other, Vec::new(), rig.at(3_060));
    for session in [OWNER, VIEWER] {
        assert_eq!(changes(&events, session), [(again, false)], "{session}");
    }
}

#[test]
fn the_record_of_items_holds_only_the_self_casts_whose_effects_the_player_still_holds() {
    let mut rig = Rig::new(100.0);
    // A shooter's and a summon's begins, whatever their item ids, record nothing.
    for (counter, item) in (1..=20).zip(100..) {
        assert_eq!(
            starts(&rig.begin(10, item, counter, SHARDS), VIEWER),
            [item]
        );
    }
    rig.begin(10, CRASH_ITEM, 21, CRASH);
    assert_eq!(rig.interaction().items().count(), 0);
    // The guard's effect lasts 0.5 s, until 520, and the tick at 560 ends it.
    rig.begin(20, GUARD_ITEM, 22, GUARD);
    assert_eq!(rig.interaction().items().collect::<Vec<_>>(), [GUARD_ITEM]);
    rig.ticks(40, 560);
    assert!(rig.held().is_empty());
    // The next self-cast's start keeps only the items an effect held comes from.
    rig.begin(570, BRAND_ITEM, 23, BRAND);
    assert_eq!(rig.interaction().items().collect::<Vec<_>>(), [BRAND_ITEM]);
}

#[test]
fn a_world_change_drops_the_interaction_and_its_cast_modifiers() {
    use trove_store::WorldKind;

    use crate::WorldTarget;

    let mut rig = Rig::new(100.0);
    rig.registry
        .create_world(&mut rig.store, "adventure-1", WorldKind::Adventure, Some(7))
        .unwrap();
    rig.begin(10, CRASH_ITEM, 1, CRASH);
    assert!(rig.begin(20, CRASH_ITEM, 2, CRASH).is_empty());
    let decision = rig
        .registry
        .request_world_change(
            &mut rig.store,
            OWNER,
            &WorldTarget::Name("adventure-1".into()),
        )
        .unwrap();
    rig.registry.transfer(&mut rig.store, &decision).unwrap();
    assert_eq!(rig.registry.world_of(OWNER), Some(decision.to));
    assert!(rig.interaction().running().is_none());
    assert_eq!(rig.interaction().queued_len(), 0);
    let sheet = &rig.player().stats;
    assert!(
        sheet
            .modifiers()
            .keys()
            .all(|key| sheet.source_of(*key) != Some(Source::Cast(CRASH_ITEM)))
    );
}

#[test]
fn a_shot_of_the_current_counter_with_no_running_ability_waits_at_the_head_and_holds_the_begin_behind_it()
 {
    let mut rig = Rig::new(100.0);
    rig.begin(10, CRASH_ITEM, 1, CRASH);
    rig.end(20, 1, CRASH);
    rig.begin(30, SHARDS_ITEM, 2, SHARDS);
    // The summon cools down: queued until 250. At the next tick it cancels the shot loop of
    // counter 2, which stays the current one with no ability running.
    assert!(rig.begin(50, CRASH_ITEM, 3, CRASH).is_empty());
    rig.ticks(80, 160);
    assert!(rig.interaction().running().is_none());
    assert_eq!(rig.interaction().current(), 2);
    // A late shot of counter 2, queued until 400, and a begin behind it.
    assert!(rig.shot(200, 2).is_empty());
    assert!(rig.begin(210, SHARDS_ITEM, 4, SHARDS).is_empty());
    let mut starts_at = Vec::new();
    for millis in (240..=520).step_by(40) {
        let events = rig.tick(millis);
        if to(&events, VIEWER).iter().any(|event| is_start(event)) {
            starts_at.push(millis);
        }
        if millis == 280 {
            assert_eq!(to(&events, OWNER), [&cancelled(3, CancelTo::Owner)]);
            assert_eq!(rig.interaction().queued_len(), 2, "the shot waits");
        }
        assert!(rig.fired().is_empty(), "{millis}: the shot never fires");
    }
    // The shot goes past its deadline at 440, and the begin behind it starts then.
    assert_eq!(starts_at, [440]);
    assert_eq!(rig.interaction().live().map(|r| r.counter), Some(4));
}

#[test]
fn only_the_run_of_rpcs_directly_behind_a_dropped_begin_goes_with_it() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 320);
    // Begin 2 (until 520) and a shot of it, begin 3 (until 580), then another shot of 2.
    assert!(rig.begin(320, CRASH_ITEM, 2, CRASH).is_empty());
    assert!(rig.shot(330, 2).is_empty());
    rig.tick(360);
    assert!(rig.begin(380, CRASH_ITEM, 3, CRASH).is_empty());
    assert!(rig.shot(390, 2).is_empty());
    let kinds = |rig: &mut Rig| -> Vec<(&'static str, i64)> {
        rig.interaction()
            .queued()
            .map(|queued| match queued {
                Queued::Begin { counter, .. } => ("begin", *counter),
                Queued::Rpc { counter, .. } => ("rpc", *counter),
                Queued::End { counter, .. } => ("end", *counter),
            })
            .collect()
    };
    assert_eq!(
        kinds(&mut rig),
        [("begin", 2), ("rpc", 2), ("begin", 3), ("rpc", 2)]
    );
    rig.ticks(400, 520);
    // Past 520, begin 2 goes with the shot directly behind it; the one behind begin 3 waits.
    let events = rig.tick(560);
    assert_eq!(
        events,
        [Outgoing::new(OWNER, cancelled(2, CancelTo::Owner))]
    );
    assert_eq!(kinds(&mut rig), [("begin", 3), ("rpc", 2)]);
    // Past 580 begin 3 goes, and the stale shot at the head after it.
    rig.tick(600);
    assert_eq!(rig.interaction().queued_len(), 0);
}

#[test]
fn a_self_cast_whose_unique_effect_the_caster_holds_is_queued_with_nothing_spent_and_refused_after_its_deadline()
 {
    let mut rig = Rig::new(100.0);
    // The effect lasts until 510; the begin's deadline is 300.
    rig.put_on_owner(10, GUARD_EFFECT, None);
    assert!(rig.begin(100, GUARD_ITEM, 1, GUARD).is_empty());
    let now = rig.at(100);
    assert_eq!(rig.player().energy(now).integer(), 100);
    assert_eq!(rig.player().cooldowns().iter().count(), 0);
    let mut refused = Vec::new();
    for (millis, events) in rig.ticks(120, 480) {
        assert!(!events.iter().any(|o| is_start(&o.event)), "{millis}");
        if to(&events, OWNER).contains(&&cancelled(1, CancelTo::Owner)) {
            refused.push(millis);
        }
    }
    assert_eq!(refused, [320]);
    assert_eq!(rig.player().cooldowns().iter().count(), 0);
    assert_eq!(rig.held(), [prefab_key(GUARD_EFFECT)]);
}

#[test]
fn a_self_cast_whose_unique_effect_ends_before_its_deadline_starts_at_the_tick_that_ends_it() {
    let mut rig = Rig::new(100.0);
    // The effect lasts until 510, the begin's deadline is 600: the tick at 520 ends the effect,
    // then runs the queue.
    rig.put_on_owner(10, GUARD_EFFECT, None);
    assert!(rig.begin(400, GUARD_ITEM, 1, GUARD).is_empty());
    let mut started = Vec::new();
    for (millis, events) in rig.ticks(440, 600) {
        if to(&events, VIEWER).iter().any(|event| is_start(event)) {
            started.push(millis);
            let removed = events
                .iter()
                .position(|o| matches!(o.event, WorldEvent::EffectRemoved { .. }))
                .unwrap();
            let added = events
                .iter()
                .position(|o| matches!(o.event, WorldEvent::EffectAdded { .. }))
                .unwrap();
            assert!(removed < added, "the old one ends, the new one comes");
        }
    }
    assert_eq!(started, [520]);
    assert_eq!(rig.interaction().live().map(|r| r.counter), Some(1));
    assert_eq!(rig.held(), [prefab_key(GUARD_EFFECT)]);
}

#[test]
fn a_self_cast_puts_its_effect_and_mods_on_the_caster_in_its_begins_events() {
    let mut rig = Rig::new(100.0);
    let events = rig.begin(10, GUARD_ITEM, 1, GUARD);
    let owner = to(&events, OWNER);
    // The start frame's order: the energy, the cooldown, then the effect's add and its mods.
    let at = |find: fn(&WorldEvent) -> bool| owner.iter().position(|event| find(event)).unwrap();
    let energy = at(|event| matches!(event, WorldEvent::EnergySet { energy: 90, .. }));
    let cooldown = at(|event| matches!(event, WorldEvent::CooldownStarted { .. }));
    let added = at(|event| matches!(event, WorldEvent::EffectAdded { .. }));
    let mods = at(|event| matches!(event, WorldEvent::EffectStatsChanged { .. }));
    assert!(
        energy < cooldown && cooldown < added && added + 1 == mods,
        "{owner:?}"
    );
    let WorldEvent::EffectAdded {
        holder,
        effect,
        map,
        prefab,
        source,
        caster,
        transient,
        ..
    } = owner[added]
    else {
        unreachable!();
    };
    assert_eq!((*holder, *caster), (OWNER_ENTITY, OWNER_ENTITY));
    // f20 true on the caster: the item is the source (OBSERVED, iceward's).
    assert_eq!(*source, Some(GUARD_ITEM as i64));
    assert_eq!(
        (*map, prefab.as_str(), *transient),
        (EffectMap::F1, GUARD_EFFECT, true)
    );
    let WorldEvent::EffectStatsChanged {
        player,
        source: from,
        change,
        ..
    } = owner[mods]
    else {
        unreachable!();
    };
    assert_eq!((*player, from), (OWNER_ENTITY, effect));
    let added_mods: Vec<Modifier> = change.added.iter().map(|(_, m)| m.clone()).collect();
    assert_eq!(added_mods, guard_mods());
    // The viewer sees the start, the add and the mods, and neither the energy nor the cooldown.
    let viewer = to(&events, VIEWER);
    assert_eq!(viewer.len(), 3, "{viewer:?}");
    assert!(is_start(viewer[0]));
    assert_eq!(viewer[1], owner[added]);
    assert_eq!(viewer[2], owner[mods]);
    let keyed: Vec<u64> = change.added.iter().map(|(key, _)| *key).collect();
    let id = effect.0;
    let sheet = &rig.player().stats;
    assert!(
        keyed
            .iter()
            .all(|key| sheet.source_of(*key) == Some(Source::Effect(id)))
    );
}

#[test]
fn a_held_apply_with_f6_and_its_child_end_at_the_tick_after_a_begin_of_an_untagged_item() {
    let mut rig = Rig::new(100.0);
    let effects = |events: &[Outgoing], removed: bool| -> Vec<EntityId> {
        let effects = to(events, VIEWER).into_iter();
        let effects = effects.filter_map(|event| match *event {
            WorldEvent::EffectAdded { effect, .. } if !removed => Some(effect),
            WorldEvent::EffectRemoved { effect, .. } if removed => Some(effect),
            _ => None,
        });
        effects.collect()
    };
    // The cast puts the cloak and its stats child on, the child told by its mods alone (the Tomb
    // Raiser's step TR3).
    let cloak = effects(&rig.begin(10, CLOAK_ITEM, 1, CLOAK), false);
    assert_eq!(cloak.len(), 1);
    let held = rig.registry.instance(rig.hub).unwrap().effects();
    let haste = prefab_key(HASTE_EFFECT);
    let child = (held.on(OWNER_ENTITY))
        .find(|held| held.prefab == haste)
        .map(|held| held.id);
    assert!(effects(&rig.tick(40), true).is_empty());
    // A dodge, whose item holds `nointeractiondespawn`, leaves them on past its tick.
    rig.input(50, dodge(2));
    assert!(effects(&rig.tick(80), true).is_empty());
    // An untagged begin: its own events first, the cloak still on ...
    let begun = rig.begin(90, SHARDS_ITEM, 3, SHARDS);
    assert_eq!(starts(&begun, VIEWER), [SHARDS_ITEM]);
    assert!(effects(&begun, true).is_empty());
    // ... then the tick ends the cloak and its child, the child's mods with it, for everyone.
    let ended = rig.tick(120);
    assert_eq!(effects(&ended, true), cloak);
    for session in [OWNER, VIEWER] {
        assert!(to(&ended, session).iter().any(|event| matches!(event,
            WorldEvent::EffectStatsChanged { effect, change, .. }
                if Some(*effect) == child && change.added.is_empty() && !change.removed.is_empty())));
    }
    assert!(rig.tick(160).is_empty());
}

/// The neon ninja's step NN8 (the design's section 2.4): worn fuel tiers follow their pool, told
/// after its change: the last tier crossed alone, or with s1.f2 each, and with s1.f4 their holder
/// begins nothing while one of their tiers is on.
#[test]
fn fuel_tiers_follow_their_pool_and_hold_begins_with_f4_while_a_tier_is_on() {
    let mut rig = Rig::new(100.0);
    // Pool 2's changes and the tiers' effects the viewer is told of, in order.
    let mut named = BTreeMap::new();
    let mut told = |events: &[Outgoing]| -> Vec<String> {
        let told = (to(events, VIEWER).into_iter()).filter_map(|event| match event {
            WorldEvent::FuelChanged { old, new, .. } => Some(format!("{old} to {new}")),
            WorldEvent::EffectAdded { effect, prefab, .. } => {
                let name = prefab.strip_prefix(&format!("{TIERS}/"))?;
                named.insert(*effect, name.to_owned());
                Some(format!("+{name}"))
            }
            WorldEvent::EffectRemoved { effect, .. } => Some(format!("-{}", named.get(effect)?)),
            _ => None,
        });
        told.collect()
    };
    let worn = vec![(STARS_ITEM, prefab_key(STARS))];
    assert!(told(&rig.registry.wear(OWNER, worn, Vec::new(), rig.at(10))).is_empty());
    let filled = told(&rig.begin(20, FILL_ITEM, 1, FILL));
    assert_eq!(filled, ["0 to 1", "+last_1", "+each_1"]);
    let filled = told(&rig.begin(60, FILL_ITEM, 2, FILL));
    assert_eq!(
        filled,
        ["1 to 2", "+last_2", "-last_1", "+each_2", "+hold_2"]
    );
    // With `hold_2` on, a fill waits and is refused past its deadline.
    assert!(rig.begin(100, FILL_ITEM, 3, FILL).is_empty());
    let waited: Vec<Outgoing> = (rig.ticks(120, 400).into_iter())
        .flat_map(|(_, events)| events)
        .collect();
    assert!(told(&waited).is_empty());
    assert!(to(&waited, OWNER).contains(&&cancelled(3, CancelTo::Owner)));
    // Ten seconds after its last change the pool empties: the cumulative tiers' effects stay.
    assert_eq!(told(&rig.tick(10_080)), ["2 to 0", "-last_2", "-hold_2"]);
    let filled = rig.begin(10_100, FILL_ITEM, 4, FILL);
    assert_eq!(starts(&filled, VIEWER), [FILL_ITEM]);
    assert_eq!(told(&filled), ["0 to 1", "+last_1"]);
}

#[test]
fn a_second_begin_of_a_unique_self_cast_with_two_charges_in_the_same_tick_is_refused_by_can_apply()
{
    let mut rig = Rig::new(100.0);
    assert_eq!(
        starts(&rig.begin(10, GUARD_ITEM, 1, GUARD), VIEWER),
        [GUARD_ITEM]
    );
    // A charge and the energy are left, but the caster holds the unique effect now.
    let charges = rig
        .player()
        .cooldowns()
        .iter()
        .next()
        .map(|(_, c)| c.charges);
    assert_eq!(charges, Some(1));
    assert!(rig.begin(10, GUARD_ITEM, 2, GUARD).is_empty());
    let now = rig.at(10);
    assert_eq!(rig.player().energy(now).integer(), 90);
    let mut refused = Vec::new();
    for (millis, events) in rig.ticks(40, 280) {
        assert!(!events.iter().any(|o| is_start(&o.event)), "{millis}");
        if to(&events, OWNER).contains(&&cancelled(2, CancelTo::Owner)) {
            refused.push(millis);
        }
    }
    assert_eq!(refused, [240]);
    assert_eq!(rig.interaction().current(), 1);
}

#[test]
fn a_queued_self_cast_puts_its_effects_on_before_the_begin_behind_it_is_checked() {
    let mut rig = Rig::new(100.0);
    crash_once(&mut rig, 480);
    // A summon waits for its cooldown, two guards behind it.
    assert!(rig.begin(500, CRASH_ITEM, 2, CRASH).is_empty());
    assert!(rig.begin(505, GUARD_ITEM, 3, GUARD).is_empty());
    assert!(rig.begin(506, GUARD_ITEM, 4, GUARD).is_empty());
    rig.ticks(520, 640);
    let events = rig.tick(680);
    // The summon starts and the first guard after it, whose effect comes on before the second
    // guard, at the head, cancels it and is refused by CanApply.
    assert_eq!(starts(&events, VIEWER), [CRASH_ITEM, GUARD_ITEM]);
    let added = events
        .iter()
        .position(|o| matches!(o.event, WorldEvent::EffectAdded { .. }))
        .unwrap();
    let cancelled_guard = events
        .iter()
        .position(|o| o.event == cancelled(3, CancelTo::Viewers))
        .unwrap();
    assert!(added < cancelled_guard, "{events:?}");
    assert_eq!(rig.interaction().queued_len(), 1);
    assert_eq!(rig.held(), [prefab_key(GUARD_EFFECT)]);
    // Past its deadline of 706, the second guard is refused.
    assert_eq!(to(&rig.tick(720), OWNER), [&cancelled(4, CancelTo::Owner)]);
}

#[test]
fn a_self_cast_with_f20_false_puts_its_effects_on_as_its_items_with_the_source_0() {
    let mut rig = Rig::new(100.0);
    let events = rig.begin(10, BRAND_ITEM, 1, BRAND);
    let added = to(&events, OWNER)
        .into_iter()
        .find_map(|event| match event {
            WorldEvent::EffectAdded { caster, source, .. } => Some((*caster, *source)),
            _ => None,
        })
        .unwrap();
    assert_eq!(added, (EntityId(BRAND_ITEM), Some(ITEM_CAST_SOURCE)));
    assert_eq!(rig.held(), [prefab_key(WARD_EFFECT)]);
}

#[test]
fn a_self_casts_effect_is_one_copy_on_the_player_however_many_item_ids_the_client_sends() {
    let mut rig = Rig::new(100.0);
    let held = |rig: &Rig| -> Vec<(EntityId, EntityId, Option<i64>)> {
        rig.registry
            .instance(rig.hub)
            .unwrap()
            .effects()
            .on(OWNER_ENTITY)
            .map(|effect| (effect.id, effect.caster, effect.source))
            .collect()
    };
    // With f20 false each id casts as itself: the copy the first id cast is refreshed by all the
    // others, at no cost and no cooldown, and keeps its caster.
    rig.begin(10, BRAND_ITEM, 1, BRAND);
    let first = held(&rig);
    assert_eq!(first.len(), 1);
    let brand = first[0].0;
    for (counter, item) in (2..=50_i64).zip(20_000..) {
        let millis = 10 + counter.unsigned_abs();
        let events = rig.begin(millis, item, counter, BRAND);
        let refreshed = WorldEvent::EffectRefreshed {
            holder: OWNER_ENTITY,
            effect: brand,
            map: EffectMap::F1,
            component: BARE_EFFECT_COMPONENT,
            index: BARE_EFFECT_COMPONENT / 2,
            source: Some(ITEM_CAST_SOURCE),
            start: rig.at(millis),
            grown: Vec::new(),
            patch: true,
        };
        for session in [OWNER, VIEWER] {
            let told = to(&events, session);
            assert!(told.contains(&&refreshed), "{counter} {session}: {told:?}");
            assert!(
                !told
                    .iter()
                    .any(|event| matches!(event, WorldEvent::EffectAdded { .. })),
                "{counter} {session}: {told:?}"
            );
        }
    }
    assert_eq!(
        held(&rig),
        [(brand, EntityId(BRAND_ITEM), Some(ITEM_CAST_SOURCE))]
    );
    assert_eq!(rig.interaction().items().collect::<Vec<_>>(), [BRAND_ITEM]);
    // With f20 true the player casts: the ward's second charge, from another id, refreshes the
    // ward's copy, its source patched to that id, beside the brand's.
    rig.begin(100, WARD_ITEM, 51, WARD);
    rig.begin(110, WARD_ITEM + 100, 52, WARD);
    let both = held(&rig);
    assert_eq!(both.len(), 2, "{both:?}");
    assert_eq!(
        (both[1].1, both[1].2),
        (OWNER_ENTITY, Some((WARD_ITEM + 100) as i64))
    );
    assert_eq!(
        rig.interaction().items().collect::<Vec<_>>(),
        [BRAND_ITEM, WARD_ITEM + 100]
    );
    // The class switch ends both.
    let events = switch_to_mage(&mut rig);
    for (effect, ..) in both {
        assert!(
            to(&events, OWNER).contains(&&WorldEvent::EffectRemoved {
                holder: OWNER_ENTITY,
                effect,
                map: EffectMap::F1,
            }),
            "{effect}: {events:?}"
        );
    }
    assert!(rig.held().is_empty());
}

#[test]
fn an_f9_true_self_cast_or_a_finder_self_cast_with_f20_false_is_not_begun() {
    let mut rig = Rig::new(100.0);
    // Each is an Other (module docs): nothing started, nothing told.
    for (counter, item, path) in [(1, LATER_ITEM, LATER), (2, CHILL_BRAND_ITEM, CHILL_BRAND)] {
        let events = rig.begin(10, item, counter, path);
        assert!(events.is_empty(), "{path}: {events:?}");
    }
    assert!(rig.held().is_empty());
}

#[test]
fn a_finders_cast_puts_nothing_on_its_caster() {
    let mut rig = Rig::new(100.0);
    let events = rig.begin(10, CHILL_ITEM, 1, CHILL);
    assert_eq!(starts(&events, VIEWER), [CHILL_ITEM]);
    assert!(
        !events
            .iter()
            .any(|o| matches!(o.event, WorldEvent::EffectAdded { .. }))
    );
    assert!(rig.held().is_empty());
}

#[test]
fn a_self_casts_spawn_on_its_caster_is_made_with_its_begin() {
    // With f20 the caster casts its effects, without it the item, whose spawns are its player's
    // (module docs): the spawner hands the player on to what it spawns either way.
    for (item, path) in [(BURST_ITEM, BURST), (BURST_BRAND_ITEM, BURST_BRAND)] {
        let mut rig = Rig::new(100.0);
        let begun = rig.begin(10, item, 1, path);
        // Its spawner's prefab at the owner, the owner its parent, to both players, after the
        // start.
        let spawned: Vec<(SessionId, &crate::ability_entities::AbilityEntityView)> = begun
            .iter()
            .filter_map(|out| match &out.event {
                WorldEvent::AbilityEntitySpawned(view) => Some((out.to, view)),
                _ => None,
            })
            .collect();
        assert_eq!(spawned.len(), 2, "{path}: {begun:?}");
        for (to, view) in &spawned {
            assert!([OWNER, VIEWER].contains(to));
            assert_eq!(
                (view.prefab.as_str(), view.caster, view.parent),
                (
                    prefab_key(BURST_BLAST).as_str(),
                    OWNER_ENTITY,
                    Some(OWNER_ENTITY)
                ),
                "{path}"
            );
        }
        assert_eq!(starts(&begun, VIEWER), [item]);
        // The 0x11A is instant: nothing is held.
        assert!(rig.held().is_empty());
    }
}

#[test]
fn a_stunned_player_has_its_begin_queued_and_refused_and_its_shot_loop_still_fires() {
    let mut rig = Rig::new(100.0);
    let mut client = Prediction::new(OWNER_ENTITY.0);
    rig.begin(10, SHARDS_ITEM, 1, SHARDS);
    // The stun lasts until 520.
    rig.put_on_owner(20, DAZE, None);
    rig.shot(30, 1);
    assert_eq!(rig.fired(), [client.next_u64()], "the running loop fires");
    // A begin while stunned: queued, nothing spent, refused past its deadline of 250.
    assert!(rig.begin(50, CRASH_ITEM, 2, CRASH).is_empty());
    let now = rig.at(50);
    assert_eq!(rig.player().energy(now).integer(), 100);
    let mut refused = Vec::new();
    let mut loop_cancelled = Vec::new();
    for (millis, events) in rig.ticks(80, 520) {
        assert!(
            !to(&events, VIEWER).iter().any(|event| is_start(event)),
            "{millis}"
        );
        if to(&events, OWNER).contains(&&cancelled(2, CancelTo::Owner)) {
            refused.push(millis);
        }
        // The stun leaves the loop alone, but the queued begin's first retry cancels it before its
        // check fails, as the exe's queue does (docs/research/abilities-icemage.md section 3.2).
        let cancel = cancelled(1, CancelTo::Viewers);
        if [OWNER, VIEWER]
            .into_iter()
            .all(|session| to(&events, session).contains(&&cancel))
        {
            loop_cancelled.push(millis);
        }
    }
    assert_eq!(refused, [280]);
    assert_eq!(loop_cancelled, [80]);
    assert!(rig.interaction().running().is_none());
    assert_eq!(rig.held(), [prefab_key(DAZE)]);
    // The tick at 560 ends the stun; a begin after it starts at once.
    rig.tick(560);
    assert!(rig.held().is_empty());
    assert_eq!(
        starts(&rig.begin(570, CRASH_ITEM, 3, CRASH), VIEWER),
        [CRASH_ITEM]
    );
}

#[test]
fn a_queue_run_fires_its_shot_before_the_self_cast_behind_it_puts_its_effects_on() {
    let mut rig = Rig::new(100.0);
    rig.begin(10, SHARDS_ITEM, 1, SHARDS);
    // A stale shot holds the queue until the next tick, with a shot of the loop and a haste
    // behind it.
    assert!(rig.shot(20, 9).is_empty());
    assert!(rig.shot(25, 1).is_empty());
    assert!(rig.begin(30, HASTE_ITEM, 2, HASTE).is_empty());
    let run = rig.tick(40);
    let told = to(&run, OWNER);
    let fired = told
        .iter()
        .position(|event| matches!(event, WorldEvent::BulletFired { .. }))
        .unwrap_or_else(|| panic!("{told:?}"));
    let added = told
        .iter()
        .position(|event| {
            matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
                if *holder == OWNER_ENTITY && *prefab == prefab_key(HASTE_EFFECT))
        })
        .unwrap_or_else(|| panic!("{told:?}"));
    // The shot's bullet fires as the queue recorded it, before the haste's effect goes on, at
    // the speed before it: 120 × 1.
    assert!(fired < added, "{told:?}");
    assert!(matches!(
        told[fired],
        WorldEvent::BulletFired { velocity, .. } if *velocity == [0.0, 0.0, 120.0]
    ));
    assert_eq!(rig.held(), [prefab_key(HASTE_EFFECT)]);
}

#[test]
fn the_shots_one_queue_run_releases_fire_by_their_arrivals_three_a_tenth_of_a_second() {
    let mut rig = Rig::new(100.0);
    let mut client = Prediction::new(OWNER_ENTITY.0);
    // The stun lasts until 520: the loop's begin at 400 waits for its end, its shots behind it.
    rig.put_on_owner(20, DAZE, None);
    assert!(rig.begin(400, SHARDS_ITEM, 1, SHARDS).is_empty());
    for millis in [410, 520, 521, 522, 530] {
        assert!(rig.shot(millis, 1).is_empty());
    }
    let draws: Vec<u64> = (0..5).map(|_| client.next_u64()).collect();
    rig.ticks(440, 520);
    assert!(rig.fired().is_empty());
    // The tick at 560 ends the stun and starts the loop, and its five shots run at once: the
    // first arrived 0.11 s before the next three, which fire, and the fifth, 10 ms after them,
    // does not.
    let run = rig.tick(560);
    assert_eq!(starts(&run, VIEWER), [SHARDS_ITEM]);
    assert_eq!(rig.fired(), draws[..4]);
}

#[test]
fn a_shooter_of_five_bullets_fires_them_in_turn_starts_again_at_a_begin_lets_three_shots_of_a_millisecond_through_and_faces_them()
 {
    let mut rig = Rig::new(100.0);
    let mut client = Prediction::new(OWNER_ENTITY.0);
    // Shots along +x, the owner facing +z (yaw 0).
    let shoot = |rig: &mut Rig, millis, counter| {
        let input = AbilityInput::Shot {
            counter,
            origin: [1.0, 2.0, 3.0],
            direction: [1.0, 0.0, 0.0],
        };
        let events = rig.input(millis, input);
        events
            .into_iter()
            .filter(|out| out.to == OWNER)
            .filter_map(|out| match out.event {
                WorldEvent::BulletFired { prefab, yaw, .. } => Some((prefab, yaw)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let mut bullets = Vec::new();
    rig.begin(0, VOLLEY_ITEM, 1, VOLLEY);
    for millis in [0, 100, 200, 300, 400, 500] {
        bullets.extend(shoot(&mut rig, millis, 1));
    }
    rig.end(510, 1, VOLLEY);
    // A new hold starts at the first again. Of four Shots within 0.1 s three fire; the fourth
    // fires none, and its turn and its draw go all the same.
    rig.begin(600, VOLLEY_ITEM, 2, VOLLEY);
    for millis in [600, 700, 700, 701, 750, 900] {
        bullets.extend(shoot(&mut rig, millis, 2));
    }
    let turns: Vec<usize> = bullets
        .iter()
        .map(|(prefab, _)| {
            VOLLEY_BULLETS
                .iter()
                .position(|path| prefab_key(path) == *prefab)
        })
        .map(Option::unwrap)
        .collect();
    assert_eq!(turns, [0, 1, 2, 3, 4, 0, 0, 1, 2, 3, 0]);
    // The Shot at 750 ms (turn 4) is the fourth within 0.1 s: its draw, the 11th, fires nothing.
    let mut draws: Vec<u64> = (0..12).map(|_| client.next_u64()).collect();
    draws.remove(10);
    assert_eq!(rig.fired(), draws);
    // The shooter's yaw for a bullet that does not face its flight, its flight's for one that
    // does.
    assert_eq!(
        bullets[..2].iter().map(|(_, yaw)| *yaw).collect::<Vec<_>>(),
        [0.0, std::f32::consts::FRAC_PI_2]
    );
}

#[test]
fn a_begin_of_an_item_of_a_triggers_slot_type_fires_it_at_the_next_tick() {
    let mut rig = Rig::new(100.0);
    rig.put_on_owner(0, RALLY, None);
    rig.put_on_owner(0, HIT_RALLY, None);
    // The ward, of no slot type, and the stillness, of slot type −1, set nothing off, not even
    // the trigger of hits, whose f14 is −1; the guard, of slot type 3, does at the next tick.
    let rallied = |rig: &Rig| {
        let rally = prefab_key(RALLY_EFFECT);
        rig.held().iter().filter(|path| **path == rally).count()
    };
    rig.begin(10, WARD_ITEM, 1, WARD);
    rig.begin(20, STILL_ITEM, 2, STILL);
    rig.tick(40);
    rig.begin(50, GUARD_ITEM, 3, GUARD);
    assert_eq!(rallied(&rig), 0);
    rig.tick(80);
    assert_eq!(rallied(&rig), 1);
}

#[test]
fn a_toggles_press_while_its_effects_are_held_is_free_and_its_end_removes_them() {
    let mut rig = Rig::new(100.0);
    assert!(rig.registry.content().abilities.engine_ready(TOGGLE));
    // What a press tells the owner: its energy, the 0x5C added or removed, its haste's mods.
    let on = prefab_key(TOGGLE_EFFECT);
    let told = |events: &[Outgoing]| {
        let told = to(events, OWNER)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::EnergySet { energy, .. } => Some(format!("energy {energy}")),
                WorldEvent::EffectAdded { prefab, .. } if *prefab == on => Some("+0x5C".into()),
                WorldEvent::EffectRemoved { .. } => Some("-0x5C".into()),
                WorldEvent::EffectStatsChanged { change, .. } if change.added.is_empty() => {
                    Some("-haste".into())
                }
                WorldEvent::EffectStatsChanged { .. } => Some("+haste".into()),
                _ => None,
            });
        told.collect::<Vec<String>>()
    };
    let paid = |energy: i32| [format!("energy {energy}"), "+0x5C".into(), "+haste".into()];
    let douse = |rig: &mut Rig, millis| {
        let now = rig.at(millis);
        let instance = rig.registry.instance_mut(rig.hub).unwrap();
        let who = (OWNER_ENTITY, OWNER_ENTITY, None);
        let events = instance.sim.apply(who, DOUSE, Via::Applier, now).events;
        assert_eq!(told(&events), ["-0x5C", "-haste"]);
    };
    // The first press pays and applies.
    assert_eq!(told(&rig.begin(10, TOGGLE_ITEM, 1, TOGGLE)), paid(70));
    assert!(told(&rig.end(20, 1, TOGGLE)).is_empty());
    // The second, while they are held, pays and applies nothing, and its slot type's trigger hears
    // it; its end removes both, told to everyone.
    rig.put_on_owner(1_000, RALLY, None);
    assert!(told(&rig.begin(1_000, TOGGLE_ITEM, 2, TOGGLE)).is_empty());
    rig.tick(1_040);
    assert!(rig.held().contains(&prefab_key(RALLY_EFFECT)));
    let ended = rig.end(1_050, 2, TOGGLE);
    assert_eq!(told(&ended), ["-0x5C", "-haste"]);
    let removed = |event: &&WorldEvent| matches!(event, WorldEvent::EffectRemoved { .. });
    assert!(to(&ended, VIEWER).iter().any(removed));
    // The next pays again; a 0x2F6 of its 0x5C after its end leaves nothing held, so the one after
    // pays too.
    assert_eq!(told(&rig.begin(2_000, TOGGLE_ITEM, 3, TOGGLE)), paid(40));
    rig.end(2_010, 3, TOGGLE);
    douse(&mut rig, 2_100);
    assert_eq!(told(&rig.begin(3_000, TOGGLE_ITEM, 4, TOGGLE)), paid(10));
    // Gone between its begin and its end, its end removes nothing, and the next press is a first
    // press again (FACT `FUN_140742d50` sets the flag from the held check), into debt.
    douse(&mut rig, 3_010);
    assert!(told(&rig.end(3_020, 4, TOGGLE)).is_empty());
    assert_eq!(told(&rig.begin(4_000, TOGGLE_ITEM, 5, TOGGLE)), paid(-20));
    rig.end(4_010, 5, TOGGLE);
    // An off press 0.2 s after that paying one waits out its queue's deadline and is refused; one
    // 0.6 s after it runs.
    assert!(rig.begin(4_200, TOGGLE_ITEM, 6, TOGGLE).is_empty());
    let ticks = rig.ticks(4_240, 4_480);
    let refused = cancelled(6, CancelTo::Owner);
    assert!(
        ticks
            .iter()
            .any(|(_, events)| to(events, OWNER).contains(&&refused))
    );
    assert!(rig.held().contains(&on));
    assert!(told(&rig.begin(4_600, TOGGLE_ITEM, 7, TOGGLE)).is_empty());
    assert_eq!(told(&rig.end(4_610, 7, TOGGLE)), ["-0x5C", "-haste"]);
}
