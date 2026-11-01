//! The class abilities' uses and the prefabs they reach, read from the user's own install and
//! skipped when it is absent (CI has none), as `tests/install.rs` does. The ice mage's figures are
//! those of docs/research/abilities-icemage.md ("the note"), sections 2 and 4, which come from
//! build 103-457. These tests were checked on 103-455 and 103-459, which give the same figures;
//! they run only on the builds of [`BUILDS`], the note's among them. Only counts, the game's own
//! field values and prefab paths are printed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use trove_content::fingerprint;
use trove_content::tables::{AbilityUses, EffectDetail, MeleeShape, Prefab, Prefabs, UseKind};
use trove_content::{Install, tables};

/// The builds these tests run on: the note's 103-457, whose figures they hold, and the two
/// installs they were checked on, 2026-10-28 (the repository's 103-455 copy and the owner's Steam
/// install, by then 103-459).
const BUILDS: [&str; 3] = [
    "STABLE-103-455-A-339046",
    "STABLE-103-457-A-339204",
    "STABLE-103-459-A-339511",
];

fn install_root() -> PathBuf {
    match std::env::var_os("TROVE_INSTALL") {
        Some(root) => PathBuf::from(root),
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("workspace root")
            .join("Trove/Games/Trove/Live"),
    }
}

/// The install of one of [`BUILDS`] with its abilities and effects, read once, or `None` (after
/// a note on stderr) when there is none or it is another build.
fn tables() -> Option<&'static (Install, AbilityUses, Prefabs)> {
    static TABLES: OnceLock<Option<(Install, AbilityUses, Prefabs)>> = OnceLock::new();
    TABLES
        .get_or_init(|| {
            let root = install_root();
            let manifest = root.join(fingerprint::MANIFEST_FILE_NAME);
            if !manifest.is_file() {
                eprintln!(
                    "no Trove install at {}: skipping the ability tests",
                    root.display()
                );
                return None;
            }
            let version = fingerprint::read_manifest_version(&manifest).expect("version");
            if !BUILDS.contains(&version.as_str()) {
                eprintln!(
                    "install is {version}, not one of {BUILDS:?}: skipping the ability tests"
                );
                return None;
            }
            let install = Install::open(&root).expect("open install");
            let catalog = tables::ItemCatalog::load(&install).expect("catalog");
            let (uses, effects) =
                AbilityUses::load(&install, &catalog, Vec::new()).expect("abilities");
            Some((install, uses, effects))
        })
        .as_ref()
}

macro_rules! require_tables {
    () => {
        match tables() {
            Some(tables) => tables,
            None => return,
        }
    };
}

/// The ice mage's prefab `name` among the reached ones.
fn icemage<'a>(effects: &'a Prefabs, name: &str) -> &'a Prefab {
    effects
        .get(&format!("abilities/icemage/{name}"))
        .unwrap_or_else(|| panic!("{name} is not reached"))
}

/// The bar abilities and the passive of the ice mage (the note's section 2).
const ICE_MAGE_BAR: [&str; 6] = [
    "basic_attack",
    "iceshards",
    "icicledrop",
    "freezeblast",
    "iceward",
    "passive_icewalking",
];

#[test]
fn the_ice_mage_abilities_hold_the_notes_numbers() {
    let (_, uses, _) = require_tables!();
    let ability = |name: &str| {
        uses.get(&format!("abilities/icemage/{name}"))
            .unwrap_or_else(|| panic!("no {name}"))
    };
    // The basic attack and iceshards: 0xBA f0 170, f1 0.17, f3 0 and f19 0.
    for name in ["basic_attack", "iceshards"] {
        let UseKind::Shooter(shooter) = &ability(name).kind else {
            panic!("{name} is no shooter")
        };
        assert_eq!(
            (shooter.speed, shooter.life, shooter.cost, shooter.cooldown),
            (170.0, 0.17, 0, 0.0),
            "{name}"
        );
        assert!(shooter.keep_shooting && shooter.interruptible, "{name}");
        assert_eq!(shooter.bone, "VFX_shoot");
    }
    // Ice Crash: 0x16E f4 15, f10 0.6, f1 5, f15 4.5, on release; it aims at the target (f17)
    // and spreads nothing (f3 0): the note's open question 21.
    let icicledrop = ability("icicledrop");
    let UseKind::Summon(summon) = &icicledrop.kind else {
        panic!("icicledrop is no summon")
    };
    assert_eq!(
        (
            summon.cost,
            summon.cooldown,
            summon.range,
            summon.height,
            summon.release
        ),
        (15.0, 0.6, 5.0, 4.5, 1)
    );
    assert!(summon.use_target);
    assert_eq!(summon.width, 0.0);
    assert_eq!(
        icicledrop.spawner.as_ref().map(|s| s.prefab.as_str()),
        Some("abilities/icemage/icicledrop_effect_icicle")
    );
    // The Big Chill: 0x10E f7 40, f3 7; the finder's sphere of 6, hostile and hurtable, random,
    // five.
    let freezeblast = ability("freezeblast");
    let UseKind::SelfCast(cast) = &freezeblast.kind else {
        panic!("freezeblast is no self-cast")
    };
    assert_eq!((cast.cost, cast.cooldown), (40, 7.0));
    assert_eq!(
        cast.effects,
        ["abilities/icemage/freezeblast_effect_spawner"]
    );
    let finder = freezeblast.finder.as_ref().expect("a finder");
    assert_eq!(finder.source, "Chunk");
    assert_eq!(finder.shape, Some(MeleeShape::Sphere { radius: 6.0 }));
    assert_eq!(
        finder.filters().collect::<Vec<_>>(),
        ["Hostile", "Hurtable"]
    );
    assert_eq!((finder.sort.as_str(), finder.count), ("Random", 5));
    // Frozen Ward: f7 55, f3 30 and its two strings.
    let UseKind::SelfCast(ward) = &ability("iceward").kind else {
        panic!("iceward is no self-cast")
    };
    assert_eq!((ward.cost, ward.cooldown), (55, 30.0));
    // Both self-casts take the caster's 0x0C (f20), finish at their animation's event 3 (f11
    // false) and apply at once (f9 false): the note's open question 21.
    for (name, fields) in [("freezeblast", cast), ("iceward", ward)] {
        assert!(fields.field_20, "{name}");
        assert!(!fields.field_11 && !fields.deferred, "{name}");
    }
    assert_eq!(
        (ward.cooldown_vfx.as_str(), ward.cooldown_sound.as_str()),
        ("$VFX_ICEMAGE_SHIELD_COOLDOWN", "$SFX_COOLDOWN")
    );
    assert!(ability("iceward").finder.is_none(), "on the caster");
    // No item modifier on any of them: their costs and cooldowns hold as written.
    for name in ICE_MAGE_BAR {
        assert!(ability(name).modifiers.is_empty(), "{name}");
    }
    // The class gem's swap puts iceshards and the highlighted passive on the class's list.
    let class: Vec<&str> = uses.class_abilities("icemage").collect();
    for name in ICE_MAGE_BAR
        .iter()
        .chain(&["passive_icewalking_highlightslot"])
    {
        let path = format!("abilities/icemage/{name}");
        assert!(class.contains(&path.as_str()), "{name}");
    }
}

#[test]
fn the_ice_mage_chains_reach_the_notes_prefabs_in_order() {
    let (_, uses, effects) = require_tables!();
    let reached = |name: &str| -> Vec<String> {
        let ability = uses.get(&format!("abilities/icemage/{name}")).unwrap();
        effects
            .reach(ability.reaches())
            .prefabs
            .iter()
            .map(|prefab| {
                prefab
                    .path
                    .trim_start_matches("abilities/icemage/")
                    .to_owned()
            })
            .collect()
    };
    assert_eq!(
        reached("basic_attack"),
        ["basic_attack_effect_bullet", "basic_attack_effect_snare"]
    );
    assert_eq!(
        reached("iceshards"),
        [
            "iceshards_bullet",
            "iceshards_npc_effect_spawner",
            "iceshards_npc_intercept_1_effect",
            "iceshards_npc_effect_stun",
            "iceshards_npc_effect_stun_immunity",
            "basic_attack_effect_snare",
            "iceshards_npc_intercept_2_effect",
            "iceshards_npc_effect_explosion_spawner",
            "iceshards_npc_effect_explosion",
        ]
    );
    assert_eq!(
        reached("icicledrop"),
        [
            "icicledrop_effect_icicle",
            "icicledrop_effect_spawner",
            "icicledrop_effect_convert_lava_transform",
            "icicledrop_effect_explosion_spawner",
            "icicledrop_effect_explosion",
            "icicledrop_effect_snare",
        ]
    );
    assert_eq!(
        reached("freezeblast"),
        [
            "freezeblast_effect_spawner",
            "freezeblast_effect_damage",
            "freezeblast_effect_stun"
        ]
    );
    assert_eq!(reached("iceward"), ["iceward_effect_shield"]);
    assert_eq!(reached("passive_icewalking"), ["passive_icewalking_effect"]);
}

#[test]
fn the_ice_mage_bullets_and_snares_hold_the_notes_numbers() {
    let (_, _, effects) = require_tables!();
    // The bullets: 350 + 2.25 × spell, power 200 and 20 a block, a sphere of 0.5; the basic one
    // pushes (0.5 × 1, at least 0.1) and snares, the shard puts the spawner on.
    let bullet = icemage(effects, "basic_attack_effect_bullet");
    let projectile = bullet.projectile.as_ref().unwrap();
    let hit = projectile.hit.hit;
    assert_eq!((hit.flat, hit.factor, hit.damage_type), (350, 2.25, 1));
    assert_eq!((hit.power, hit.block_damage), (Some(200), 20));
    assert_eq!(
        (hit.knockback, hit.knockback_factor, hit.knockback_min),
        (0.5, 1.0, 0.1)
    );
    assert_eq!(
        projectile.hit.on_hit,
        "abilities/icemage/basic_attack_effect_snare"
    );
    assert_eq!(projectile.shape, Some(MeleeShape::Sphere { radius: 0.5 }));
    assert_eq!((projectile.mask, bullet.gravity), (0x40F, Some(0.0)));
    let shard = icemage(effects, "iceshards_bullet")
        .projectile
        .as_ref()
        .unwrap();
    assert_eq!(shard.hit.hit.knockback, 0.0);
    assert_eq!(
        shard.hit.on_hit,
        "abilities/icemage/iceshards_npc_effect_spawner"
    );
    assert_eq!(shard.field_19, 1);
    assert_eq!(
        (shard.impact_vfx.as_str(), shard.impact_sound.as_str()),
        (
            "$VFX_ICEMAGE_FREEZEBLAST_DAMAGE",
            "$SFX_ICEMAGE_GEM_ABLTY_ICICLE_HIT_SNARE"
        )
    );
    // The snares: 3.5 s, MovementSpeed × 0.36 labelled `icemagebasic`, the holder as source.
    for name in ["basic_attack_effect_snare", "icicledrop_effect_snare"] {
        let snare = icemage(effects, name);
        let effect = snare.effect.as_ref().unwrap();
        assert_eq!(effect.base.duration, 3.5, "{name}");
        let EffectDetail::Stats(stats) = &effect.detail else {
            panic!("{name}")
        };
        assert!(stats.holder_is_source);
        assert_eq!(
            stats
                .modifiers
                .iter()
                .map(|m| (m.stat, m.op, m.amount, m.label.as_str()))
                .collect::<Vec<_>>(),
            [(8, 4, 0.36, "icemagebasic")]
        );
        assert_eq!(snare.tags, ["ability_snare"]);
    }
}

#[test]
fn the_iceshards_chain_stuns_once_counts_and_explodes() {
    let (_, _, effects) = require_tables!();
    // The spawner applies four effects, in order.
    let spawner = icemage(effects, "iceshards_npc_effect_spawner");
    let Some(EffectDetail::Apply(apply)) = spawner.effect.as_ref().map(|e| &e.detail) else {
        panic!("no applier")
    };
    assert_eq!(
        apply.effects,
        [
            "abilities/icemage/iceshards_npc_intercept_1_effect",
            "abilities/icemage/iceshards_npc_effect_stun",
            "abilities/icemage/iceshards_npc_effect_stun_immunity",
            "abilities/icemage/basic_attack_effect_snare"
        ]
    );
    // The stuns: 1 s and 3.5 s, × 0.7 on a player, unique, immune with `nostun`, freezing the
    // holder's animation.
    for (name, seconds) in [
        ("iceshards_npc_effect_stun", 1.0),
        ("freezeblast_effect_stun", 3.5),
    ] {
        let stun = icemage(effects, name);
        let effect = stun.effect.as_ref().unwrap();
        assert_eq!(
            (effect.base.duration, effect.base.player_factor),
            (seconds, 0.7),
            "{name}"
        );
        assert!(effect.base.unique);
        assert_eq!(effect.base.immunity, ["nostun"]);
        assert!(matches!(effect.detail, EffectDetail::Stun(stun) if stun.freezes_animation));
        assert_eq!(stun.tags, ["stay in combat", "no attack"]);
        assert!(stun.has(0x1E8), "the frozen material");
    }
    // The immunity never ends and blocks the stun; the counters last 5 s and become the next.
    let immunity = icemage(effects, "iceshards_npc_effect_stun_immunity");
    let effect = immunity.effect.as_ref().unwrap();
    assert!(effect.base.duration < 0.0 && effect.base.unique);
    let EffectDetail::Intercept(intercept) = &effect.detail else {
        panic!("no intercept")
    };
    assert_eq!(intercept.entries.len(), 1);
    assert_eq!(intercept.entries[0].into, "");
    assert_eq!(
        intercept.entries[0].intercepts,
        ["abilities/icemage/iceshards_npc_effect_stun"]
    );
    for (name, into) in [
        (
            "iceshards_npc_intercept_1_effect",
            "abilities/icemage/iceshards_npc_intercept_2_effect",
        ),
        (
            "iceshards_npc_intercept_2_effect",
            "abilities/icemage/iceshards_npc_effect_explosion_spawner",
        ),
    ] {
        let effect = icemage(effects, name).effect.as_ref().unwrap();
        assert_eq!(effect.base.duration, 5.0);
        let EffectDetail::Intercept(intercept) = &effect.detail else {
            panic!("{name}")
        };
        assert_eq!(intercept.mode, 1);
        assert!(intercept.field_3 && intercept.field_6 && intercept.field_9 && intercept.field_10);
        assert_eq!(intercept.entries[0].into, into);
        assert_eq!(
            intercept.entries[0].intercepts,
            ["abilities/icemage/iceshards_npc_effect_spawner"]
        );
    }
    assert_eq!(
        icemage(effects, "iceshards_npc_effect_explosion_spawner")
            .effect
            .as_ref()
            .unwrap()
            .base
            .immunity,
        ["pinata_abuse_prevention"]
    );
}

#[test]
fn the_ice_mage_explosions_and_their_spawners_hold_the_notes_numbers() {
    let (_, _, effects) = require_tables!();
    // The spawners hand on stats 45, 46, 1, 7 and 22.
    for (name, boom) in [
        (
            "iceshards_npc_effect_explosion_spawner",
            "iceshards_npc_effect_explosion",
        ),
        (
            "icicledrop_effect_explosion_spawner",
            "icicledrop_effect_explosion",
        ),
    ] {
        let effect = icemage(effects, name).effect.as_ref().unwrap();
        let EffectDetail::Spawn(spawn) = &effect.detail else {
            panic!("{name}")
        };
        assert_eq!(spawn.prefabs, [format!("abilities/icemage/{boom}")]);
        assert_eq!(spawn.stats, [45, 46, 1, 7, 22]);
        assert!(
            icemage(effects, boom).stats.is_none(),
            "{boom} holds no 0x0E"
        );
        assert_eq!(spawn.place, "Basic");
    }
    // One hit within 3.2, at most 100 targets, power 200 and 10 a block.
    for (name, factor, knockback) in [
        ("iceshards_npc_effect_explosion", 6.25, 0.5),
        ("icicledrop_effect_explosion", 7.5, 2.0),
    ] {
        let explosion = icemage(effects, name).explosion.as_ref().unwrap();
        let hit = explosion.hit.hit;
        assert_eq!(
            (hit.flat, hit.factor, hit.knockback),
            (25, factor, knockback)
        );
        assert_eq!((hit.power, hit.block_damage), (Some(200), 10));
        assert_eq!(explosion.shape, Some(MeleeShape::Sphere { radius: 3.2 }));
        assert_eq!(explosion.max_targets, 100);
    }
    let icicle_blast = icemage(effects, "icicledrop_effect_explosion")
        .explosion
        .as_ref()
        .unwrap();
    assert_eq!(icicle_blast.hit.hit.stability_ignored, 0.35);
    assert_eq!(
        icicle_blast.hit.on_hit,
        "abilities/icemage/icicledrop_effect_snare"
    );
}

#[test]
fn ice_crash_drops_an_icicle_whose_impact_spawns_the_explosion() {
    let (_, uses, effects) = require_tables!();
    let summoned = uses
        .get("abilities/icemage/icicledrop")
        .and_then(|ability| ability.spawner.as_ref())
        .unwrap();
    assert_eq!((summoned.spawn_type, summoned.rank), (1, -1));
    assert_eq!(summoned.stats, [45, 46, 1, 7, 22]);
    // The icicle: no hit, gravity −24, no hit shape, the ice chunk, no 0x0E; its impact the
    // spawner, handing on the same five.
    let icicle = icemage(effects, "icicledrop_effect_icicle");
    assert!(icicle.stats.is_none());
    let handed = icicle.spawner.as_ref().map(|s| s.stats.as_slice());
    assert_eq!(handed, Some(&[45, 46, 1, 7, 22][..]));
    let projectile = icicle.projectile.as_ref().unwrap();
    assert_eq!(projectile.hit.hit.damage_type, -1);
    assert!(!projectile.hit.hit.deals_damage());
    assert_eq!((icicle.gravity, projectile.shape), (Some(-24.0), None));
    assert_eq!(
        icicle.spawner.as_ref().map(|s| s.prefab.as_str()),
        Some("abilities/icemage/icicledrop_effect_spawner")
    );
    assert_eq!(
        icicle.model.as_ref().map(|m| m.blueprint.as_str()),
        Some("C_P_ice_chunk")
    );
    // The impact entity: gone after 1 s; at spawn the lava converter inline and the explosion
    // spawner.
    let impact = icemage(effects, "icicledrop_effect_spawner");
    assert_eq!(impact.lifetime, Some(1.0));
    // Its 0x0E is the client's base array: stats 11, 12, 24, 45 and 46 at 1, the rest 0.
    let ones = [11, 12, 24, 45, 46];
    let base = (0..47).map(|stat| if ones.contains(&stat) { 1.0 } else { 0.0 });
    assert_eq!(impact.stats, Some(base.collect()));
    let at_spawn = impact.at_spawn.as_ref().unwrap();
    assert_eq!(at_spawn.inline.len(), 1);
    assert_eq!(at_spawn.inline[0].class, "spawneffectseffect");
    assert_eq!(
        at_spawn.inline[0].effects,
        ["abilities/icemage/icicledrop_effect_convert_lava_transform"]
    );
    assert_eq!(
        at_spawn.effects,
        ["abilities/icemage/icicledrop_effect_explosion_spawner"]
    );
    let lava = icemage(effects, "icicledrop_effect_convert_lava_transform");
    assert_eq!(lava.effect.as_ref().map(|e| e.component), Some(0x1F4));
}

#[test]
fn the_conveyances_block_converters_read_their_filters_shapes_and_periods() {
    let (_, _, prefabs) = require_tables!();
    let converter = |name: &str| {
        let path = format!("abilities/equipment/{name}");
        prefabs.get(&path).unwrap().converter
    };
    let read = |name| {
        let read = converter(name).unwrap();
        assert_eq!(read.period, 1.0 / 60.0);
        (read.hardness, read.refused_flags, read.shape, read.offset)
    };
    let box_of = |size| MeleeShape::Box { size };
    assert_eq!(
        read("mount_block_harvester"),
        ([100, 100], 2, box_of([1.0; 3]), [0.0, 0.5, 0.0])
    );
    assert_eq!(
        read("mount_block_destroyer"),
        ([0, 500], 2, box_of([2.0, 1.0, 2.0]), [0.0, 1.0, 0.0])
    );
    let drill = MeleeShape::Lengthwise {
        radius: 0.65,
        length: 1.45,
    };
    assert_eq!(
        read("mount_block_destroyer_drill"),
        ([0, 500], 2, drill, [0.0, 0.7, 0.0])
    );
    // A clause it does not read, a mode it does not run: they stay off.
    assert_eq!(converter("mount_block_garden_withered"), None);
    assert_eq!(converter("mount_block_water_ice"), None);
}

#[test]
fn the_big_chill_ticks_and_frozen_ward_shields_with_the_notes_numbers() {
    let (_, _, effects) = require_tables!();
    // The damage: 3.5 s; 4.0 × spell at the start with the stun, 0.69 × the class's type every
    // 0.5 s, critical × 0.5; a hit of nothing at the end.
    let damage = icemage(effects, "freezeblast_effect_damage")
        .effect
        .as_ref()
        .unwrap();
    assert_eq!(damage.base.duration, 3.5);
    let EffectDetail::Damage(over_time) = &damage.detail else {
        panic!("no damage over time")
    };
    let (start, tick, end) = (over_time.start.hit, over_time.tick.hit, over_time.end.hit);
    assert_eq!(
        (start.factor, start.damage_type, start.critical),
        (4.0, 1, 0.5)
    );
    assert_eq!(
        over_time.start.on_hit,
        "abilities/icemage/freezeblast_effect_stun"
    );
    assert_eq!(
        (tick.factor, tick.damage_type, tick.critical),
        (0.69, 4, 0.5)
    );
    assert_eq!(end.factor, 0.0);
    assert_eq!(over_time.interval, 0.5);
    // The ward: 6 s; its four mods; every hit clamped to 0, without limit, kept when used, and no
    // distance gate (s2.f14 and f15 0: the note's open question 21).
    let shield = icemage(effects, "iceward_effect_shield");
    let effect = shield.effect.as_ref().unwrap();
    assert_eq!(effect.base.duration, 6.0);
    let EffectDetail::Shield {
        stats,
        shield: ward,
    } = &effect.detail
    else {
        panic!("no shield")
    };
    assert_eq!(
        stats
            .modifiers
            .iter()
            .map(|m| (m.stat, m.op, m.amount, m.label.as_str()))
            .collect::<Vec<_>>(),
        [
            (11, 1, -0.5, "iceward"),
            (8, 1, 50.0, "iceward"),
            (1, 4, 2.0, "iceward"),
            (15, 4, 5.0, "iceward")
        ]
    );
    assert!(!stats.holder_is_source);
    assert_eq!(
        (
            ward.clamp_min,
            ward.clamp_max,
            ward.uses,
            ward.threshold,
            ward.consumed
        ),
        (0.0, 0.0, -1, 0.0, false)
    );
    assert_eq!((ward.min_distance, ward.max_distance), (0, 0));
    assert_eq!(shield.tags, ["transient", "frozenward"]);
    // Coldhearted: a bare effect that never ends, `no slipping`.
    let passive = icemage(effects, "passive_icewalking_effect");
    let effect = passive.effect.as_ref().unwrap();
    assert_eq!(effect.detail, EffectDetail::Bare);
    assert!(effect.base.duration < 0.0);
    assert_eq!(passive.tags, ["no slipping"]);
}

#[test]
fn the_ice_mage_class_prefers_spell_damage() {
    let (install, _, _) = require_tables!();
    let gear = tables::load_class_gear(install).expect("class gear");
    assert_eq!(gear["icemage"].preferred_damage_type, Some(1));
}

#[test]
fn the_knights_redirect_spawner_finds_its_friends_within_eight_blocks() {
    let (_, _, effects) = require_tables!();
    let spawner = effects
        .get("abilities/knight/shield_heal_redirect_spawner")
        .expect("reached from the knight's bar");
    let finder = spawner.finder.as_ref().expect("a finder on an effect");
    assert_eq!(finder.source, "Chunk");
    assert_eq!(finder.shape, Some(MeleeShape::Sphere { radius: 8.0 }));
    assert_eq!(finder.filters().collect::<Vec<_>>(), ["Friendly"]);
    assert_eq!((finder.sort.as_str(), finder.count), ("None", -4));
}

#[test]
fn three_ice_mage_prefabs_are_dead() {
    let (install, uses, effects) = require_tables!();
    // The table holds every ability prefab; these are reached from no class ability.
    let reached = effects.reach(uses.iter().flat_map(|ability| ability.reaches()));
    for name in [
        "iceshards_npc_effect_snare",
        "active_halestorm_aoe_npc",
        "active_halestorm_aoe_npc_effect",
    ] {
        let path = format!("abilities/icemage/{name}");
        assert!(
            install.entry(&format!("prefabs/{path}.binfab")).is_some(),
            "{name} is in the install"
        );
        assert!(effects.get(&path).is_some(), "{name} is in the table");
        let found = reached.prefabs.iter().any(|prefab| prefab.path == path);
        assert!(!found, "{name} is reached");
        assert!(uses.get(&path).is_none(), "{name} is an ability");
    }
    // The snare names a prefab the install does not hold.
    assert!(
        install
            .entry("prefabs/abilities/icemage/iceshards_npc_effect_counter.binfab")
            .is_none()
    );
}

/// The census of every class: its abilities' use kinds, the effect kinds they reach, which are
/// engine-ready, and the kinds the others lack, printed as counts (plan step 1).
#[test]
fn the_census_counts_use_and_effect_kinds_per_class_and_the_engine_ready_abilities() {
    let (_, uses, effects) = require_tables!();
    let mut lacking: BTreeMap<u64, usize> = BTreeMap::new();
    // The passive kinds with an INFERRED reason, and the ready abilities that rest on each.
    let inferred: Vec<u64> = tables::PASSIVE
        .iter()
        .filter(|(_, why)| why.contains("INFERRED"))
        .map(|(kind, _)| *kind)
        .collect();
    let mut resting: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let mut ready_total = 0;
    for class in uses.classes() {
        let mut use_kinds: BTreeMap<String, usize> = BTreeMap::new();
        let mut effect_kinds: BTreeMap<u64, usize> = BTreeMap::new();
        let mut ready = Vec::new();
        let mut abilities = 0;
        for path in uses.class_abilities(class) {
            let Some(ability) = uses.get(path) else {
                continue;
            };
            abilities += 1;
            let kind = ability
                .kind
                .component()
                .map_or_else(|| "none".to_owned(), |kind| format!("{kind:#x}"));
            *use_kinds.entry(kind).or_default() += 1;
            for prefab in effects.reach(ability.reaches()).prefabs {
                if let Some(effect) = &prefab.effect {
                    *effect_kinds.entry(effect.component).or_default() += 1;
                }
            }
            let readiness = uses.readiness(path).expect("held");
            if readiness.is_ready() {
                ready.push(path.rsplit('/').next().unwrap_or(path).to_owned());
                for kind in inferred
                    .iter()
                    .filter(|kind| readiness.kinds.contains_key(kind))
                {
                    resting.entry(*kind).or_default().push(path.to_owned());
                }
            } else {
                for kind in readiness.unknown() {
                    *lacking.entry(kind).or_default() += 1;
                }
            }
        }
        ready_total += ready.len();
        let use_kinds: Vec<String> = use_kinds
            .iter()
            .map(|(kind, n)| format!("{kind}:{n}"))
            .collect();
        let effect_kinds: Vec<String> = effect_kinds
            .iter()
            .map(|(kind, n)| format!("{kind:#x}:{n}"))
            .collect();
        eprintln!(
            "{class}: {abilities} abilities; uses [{}]; effects [{}]; engine-ready {}: {}",
            use_kinds.join(" "),
            effect_kinds.join(" "),
            ready.len(),
            ready.join(" ")
        );
    }
    let lacking: Vec<String> = lacking
        .iter()
        .map(|(kind, n)| format!("{kind:#x}:{n}"))
        .collect();
    eprintln!(
        "{} abilities, {} prefabs reached, {} missing, {} unreadable; engine-ready {ready_total}; \
         kinds in no list (abilities lacking each): {}",
        uses.len(),
        effects.len(),
        effects.missing().count() + uses.missing().count(),
        effects.unreadable().count(),
        lacking.join(" ")
    );
    for (kind, paths) in &resting {
        eprintln!(
            "engine-ready only while {kind:#x} counts as passive (INFERRED): {}",
            paths.join(" ")
        );
    }
    // Beside them, the ready use items and gems no class lists (strike step B2, chloromancer
    // step C9).
    let listed: BTreeSet<&str> = uses
        .classes()
        .flat_map(|class| uses.class_abilities(class))
        .collect();
    let use_items = uses
        .iter()
        .filter(|held| !listed.contains(held.path.as_str()) && uses.engine_ready(&held.path))
        .filter(|held| {
            [
                tables::THROWER_USE,
                tables::LAUNCHER_USE,
                tables::ITEM_EFFECTS_USE,
            ]
            .iter()
            .any(|kind| held.components.contains(kind))
        })
        .count();
    let ready_listed = listed.iter().filter(|path| uses.engine_ready(path)).count();
    assert_eq!(ready_listed + use_items, uses.engine_ready_count());
    // All five of the ice mage's bar abilities and its passive run on the engine, with the
    // class gem's iceshards and highlighted passive.
    for name in ICE_MAGE_BAR
        .iter()
        .chain(&["passive_icewalking_highlightslot"])
    {
        let path = format!("abilities/icemage/{name}");
        let readiness = uses.readiness(&path).expect("held");
        assert!(readiness.is_ready(), "{name}: {readiness:?}");
    }
    // The ice mage's abilities the mods' swap adds are read but not ready: a summon of 0x184.
    let mods = uses
        .get("abilities/mods_02/icemage/primaryability_aoe_ability")
        .expect("swapped onto the ice mage's bar");
    assert!(
        uses.class_abilities("icemage")
            .any(|path| path == mods.path.as_str())
    );
    assert!(!uses.engine_ready(&mods.path));
    assert!(uses.len() > 100, "{} abilities", uses.len());
}

/// The fuses run by their data (strike B4): a bag's big bomb on the engine, and the Boomeranger's
/// bomb, whose chain runs while its own f24 keeps it off until its class's step.
#[test]
fn the_big_bomb_and_the_boomerangers_bomb_are_fuses_by_their_data() {
    let (install, uses, prefabs) = require_tables!();
    let explosion_of = |path: &str| {
        let fuse = prefabs.get(path).expect("held");
        assert!(fuse.is_fuse(), "{path}");
        assert_eq!(fuse.max_health(), Some(1_000_000.0));
        let detail = |at: usize| prefabs.get(&format!("{path}#{at}")).expect("inline");
        let (dying, timer) = (detail(0).effect.as_ref(), detail(1).effect.as_ref());
        let (Some(EffectDetail::Trigger(dying)), Some(EffectDetail::Periodic(period))) =
            (dying.map(|e| &e.detail), timer.map(|e| &e.detail))
        else {
            panic!("{fuse:?}");
        };
        assert!(dying.on_death && dying.applies.by_holder && dying.unread.is_empty());
        assert!(!period.applies.by_holder && !period.at_once);
        assert_eq!(period.period, 1.5);
        let trigger = prefabs.get(&period.applies.effect).expect("the trigger");
        let Some(EffectDetail::Damage(damage)) = trigger.effect.as_ref().map(|e| &e.detail) else {
            panic!("{trigger:?}");
        };
        assert_eq!(damage.start.hit.health_share, 100.0);
        let lit = prefabs.get(&dying.applies.effect).expect("its spawn");
        let Some(EffectDetail::Spawn(spawn)) = lit.effect.as_ref().map(|e| &e.detail) else {
            panic!("{lit:?}");
        };
        let blast = prefabs.get(&spawn.prefabs[0]).expect("its explosion");
        let blast = blast.explosion.as_ref().expect("0xB2");
        (
            blast.shape,
            blast.offset,
            blast.hit.hit.power,
            blast.hit.hit.block_damage,
        )
    };
    let upright = |radius, length| Some(MeleeShape::Upright { radius, length });
    assert_eq!(
        explosion_of("abilities/item/bigbomb_effect_bomb"),
        (upright(3.75, 3.75), [0.0, -3.25, 0.0], Some(200), 10_000)
    );
    assert!(uses.engine_ready("item/bigbomb"));
    assert_eq!(
        explosion_of("abilities/adventurer/bomb_effect_bomb"),
        (upright(3.25, 0.5), [0.0, 3.25, 0.0], Some(500), 10_000)
    );
    let path = "abilities/adventurer/bomb";
    let entry = install
        .entry(&format!("prefabs/{path}.binfab"))
        .expect("held");
    let data = install.read_entry(entry).expect("read");
    let item = tables::AbilityUse::read(path, &data).expect("an item");
    let UseKind::Thrower(throw) = &item.kind else {
        panic!("{item:?}");
    };
    assert_eq!(
        (throw.speed, throw.gravity, throw.cooldown),
        (20.0, -30.0, 20.0)
    );
    assert_eq!(throw.masks[0], [1]);
    let ready = tables::Readiness::of(&item, prefabs);
    assert_eq!(ready.unread, [path], "its f24 alone: {ready:?}");
    assert!(ready.unknown().next().is_none() && ready.unknown_classes.is_empty());
}

/// The catalog's throwers and launchers, wherever they sit, are use items (strike B2 and B3).
#[test]
fn the_catalogs_throwers_and_launchers_are_use_items() {
    let (install, uses, _) = require_tables!();
    let holders = |kind: u64| {
        uses.iter()
            .filter(move |held| held.components.contains(&kind))
    };
    // OBSERVED, the install: 293 prefabs hold 0x72 and 127 hold 0x222, all of them items.
    assert_eq!(holders(tables::THROWER_USE).count(), 293);
    assert_eq!(holders(tables::LAUNCHER_USE).count(), 127);
    assert!(holders(tables::THROWER_USE).all(|held| matches!(held.kind, UseKind::Thrower(_))));
    assert!(holders(tables::LAUNCHER_USE).all(|held| matches!(held.kind, UseKind::Launcher(_))));
    let bomb = uses.get("item/bomb").expect("the bomb");
    assert_eq!(
        bomb.kind,
        UseKind::Thrower(tables::Thrower {
            bullet: "abilities/item/bomb_projectile".into(),
            speed: 36.0,
            gravity: -46.0,
            consumes: true,
            slow: 0.5,
            cost: 0.0,
            predicted: true,
            cooldown: 0.0,
            fuel: 0.0,
            field_22: false,
            masks: [Vec::new(), Vec::new()],
            charges: 1,
        })
    );
    // Its own 0x1DE is its client's to check; the trickster's glitterbomb's 25 energy runs.
    assert!(uses.engine_ready("item/bomb"));
    let glitter = uses
        .readiness("abilities/trickster/glitterbomb")
        .expect("held");
    assert!(glitter.unread.is_empty(), "{glitter:?}");
    // A conveyance's slot-29 accessory is an engine-ready launcher standing in for slot 17: the
    // pirate dragon's cannon at its head and a galleon's.
    let gun = |conveyance: &str| {
        let entry = install.entry(&format!("prefabs/{conveyance}.binfab"));
        let data = install.read_entry(entry.expect("held")).expect("read");
        let item = tables::item_def(conveyance, &data).expect("an item");
        let slot = tables::slot_type::MOUNT_BASIC_ABILITY;
        let part = item.accessories.into_iter().find(|p| p.slot_type == slot);
        let part = part.expect("a gun");
        assert_eq!(part.stands_for, tables::slot_type::BASIC_ABILITY);
        assert!(uses.engine_ready(&part.prefab), "{}", part.prefab);
        match &uses.get(&part.prefab).expect("held").kind {
            UseKind::Launcher(launcher) => (part.attach_point, launcher.clone()),
            other => panic!("{other:?}"),
        }
    };
    let pirate = tables::Launcher {
        bullet: "abilities/dragon/pirate_cannon_projectile".into(),
        cost: 0.0,
        speed: 80.0,
        gravity: -70.0,
        cooldown: 1.2,
        bone: "VFX_snout".into(),
        lift: -0.25,
        repeat: false,
        life: None,
        mask: Vec::new(),
    };
    let head = "AP_head".to_owned();
    assert_eq!(gun("collections/mount/dragon_pirate"), (head, pirate));
    let (point, galleon) = gun("collections/boat/galleon_basic");
    assert_eq!(point, "AP_cannon");
    let numbers = [galleon.speed, galleon.gravity, galleon.lift];
    assert_eq!(numbers, [45.0, -30.0, 0.5]);
}

#[test]
fn an_ability_whose_chain_swaps_abilities_in_combat_runs_and_the_class_gems_are_worn() {
    let (_, uses, effects) = require_tables!();
    for (ability, swap) in [
        (
            "abilities/chloromancer/spawn_random_seedlings",
            "abilities/chloromancer/big_effect_swapabilities",
        ),
        (
            "abilities/gunslinger/revamp/always_charge",
            "abilities/gunslinger/revamp/always_charge_swap_effect",
        ),
    ] {
        let reached = uses
            .get(ability)
            .map(|held| effects.reach(held.reaches()).prefabs)
            .unwrap_or_else(|| panic!("{ability} is not held"));
        assert!(
            reached.iter().any(|prefab| prefab.path == swap
                && prefab.effect.as_ref().map(|e| e.component) == Some(tables::SWAP_COMPONENT)),
            "{ability} reaches no {swap}"
        );
        let readiness = uses.readiness(ability).expect("held");
        assert_eq!(readiness.unknown().next(), None, "{ability}");
    }
    assert!(uses.engine_ready("abilities/chloromancer/spawn_random_seedlings"));
    // The chloromancer's class gem wears its two augments, cast by no one.
    let gem = uses
        .get("item/gem/large/blue_chloromancer_t110")
        .expect("held");
    let UseKind::ItemEffects(worn) = &gem.kind else {
        panic!("{:?}", gem.kind);
    };
    let augments = [
        "abilities/chloromancer/chloromancer_gatling_spawner_primary",
        "abilities/chloromancer/chloromancer_gatling_spawner",
    ];
    assert_eq!(worn.effects, augments.map(String::from));
    assert!(!worn.casts);
    assert!(uses.engine_ready(&gem.path));
}

#[test]
fn the_chloromancers_plants_heal_on_timers_by_power_rank_bands_and_hold_their_full_spawners() {
    let (install, _, _) = require_tables!();
    let read = |path: &str| {
        let data = install.read(&format!("prefabs/{path}.binfab")).unwrap();
        Prefab::read(path, &data).unwrap_or_else(|| panic!("{path}"))
    };
    let detail = |path: &str| read(path).effect.expect(path).detail;
    let periodic = |path: &str| match detail(path) {
        EffectDetail::Periodic(periodic) => periodic,
        other => panic!("{path}: {other:?}"),
    };
    let apply = |path: &str| match detail(path) {
        EffectDetail::Apply(apply) => apply,
        other => panic!("{path}: {other:?}"),
    };
    let heal = |path: &str| {
        let prefab = read(path);
        let EffectDetail::Heal(heal) = prefab.effect.expect(path).detail else {
            panic!("{path}");
        };
        let conditions = prefab.requirements.map(|r| r.conditions);
        (heal.health_share, conditions.unwrap_or_default())
    };
    let rank = |low, high, mode| tables::Condition::PowerRank { low, high, mode };
    // The small plants' timer: every 0.33 s, first after one period, through a one-shot 0x5C over
    // eleven heals in power rank bands of 10,000.
    let timer = periodic("abilities/chloromancer/seedling_lasher_effect_bulb_heal_spawner");
    assert_eq!(
        (timer.period, timer.always, timer.at_once),
        (0.33, true, false)
    );
    let splitter = apply(&timer.applies.effect);
    assert!(!splitter.held);
    let bands: Vec<_> = splitter.effects.iter().map(|path| heal(path)).collect();
    let shares = [0.2, 0.22, 0.24, 0.26, 0.28, 0.3, 0.32, 0.34, 0.36, 0.38];
    for (band, share) in (0..).zip(shares) {
        let low = 10_000 * band;
        assert_eq!(
            bands[band as usize],
            (share, vec![rank(low, low + 9_999, 2)])
        );
    }
    assert_eq!(bands[10], (0.4, vec![rank(100_000, 0, 0)]));
    // The big plants': 0.2 every 0.1 s, applied by the timer itself, no band.
    let big =
        periodic("abilities/chloromancer/ultimate/big_seedling_lasher_effect_bulb_heal_spawner");
    assert_eq!(
        (big.period, heal(&big.applies.effect)),
        (0.1, (0.2, Vec::new()))
    );
    // The bloom's full heal takes the plants tagged as such.
    let tags = tables::Condition::Tags(vec!["chloromancerfullheal".into()]);
    assert_eq!(
        heal("abilities/chloromancer/seedling_effect_flower_fullhealth_aoe_effect_heal_full"),
        (1.0, vec![tags])
    );
    // The gatling's full spawner is held, silent and tagged, and has the plant go 5.5 s later;
    // Empowered Growth's is held, told and takes its swap with it at its end.
    let full = "abilities/chloromancer/chloromancer_gatling_effect_fullhealth_spawner";
    let spawner = apply(full);
    let flags =
        |apply: &tables::ApplyEffects| (apply.held, apply.ends_children, apply.icon.clone());
    assert_eq!(flags(&spawner), (true, false, String::new()));
    assert_eq!(read(full).tags, ["chloromancergatlingfullheal"]);
    let lifetime = read(&spawner.effects[0]);
    assert_eq!((lifetime.effect, lifetime.sets_removal), (None, Some(5.5)));
    let growth = apply("abilities/chloromancer/big_effect_spawn_default");
    let icon = "ui/ability_icons/icon_chloromancer_ult.png";
    assert_eq!(flags(&growth), (true, true, icon.to_owned()));
    // The ice mage's two 0x5C still go once they applied.
    for name in ["freezeblast_effect_spawner", "iceshards_npc_effect_spawner"] {
        assert!(!apply(&format!("abilities/icemage/{name}")).held, "{name}");
    }
}

#[test]
fn the_chloromancers_triggers_fire_on_full_hits_and_begins_and_its_auras_pick_by_finder() {
    let (install, _, _) = require_tables!();
    let read = |path: &str| {
        let path = format!("abilities/chloromancer/{path}");
        let data = install.read(&format!("prefabs/{path}.binfab")).unwrap();
        Prefab::read(&path, &data).unwrap_or_else(|| panic!("{path}"))
    };
    let trigger = |path: &str| match read(path).effect.expect(path).detail {
        EffectDetail::Trigger(trigger) => trigger,
        other => panic!("{path}: {other:?}"),
    };
    // A plant's full trigger: a heal to its whole most, on itself, cast by its owner.
    let full = trigger("chloromancer_gatling_effect_fullhealth_trigger");
    let event = (full.on_healed, full.health_share, full.on_holder);
    assert_eq!(
        (event, full.applies.by_holder, full.cooldown),
        ((true, 1.0, true), true, 0.0)
    );
    assert!(full.unread.is_empty());
    // The flower's death trigger, on itself too, cast by no one.
    let death = trigger("seedling_effect_death_trigger");
    assert_eq!(
        (death.on_healed, death.on_holder, death.applies.by_holder),
        (true, true, false)
    );
    // Mini Bloom: a basic attack's hit dealt, 15 % at most every 2.5 s, on the victim.
    let bloom = trigger("minibloom_spawner");
    let dealt = (bloom.on_dealt, bloom.dealt_tag.as_str(), bloom.on_holder);
    assert_eq!(
        (dealt, bloom.chance, bloom.cooldown),
        ((true, "basicattack", false), 0.15, 2.5)
    );
    // Its seed goes from 2 above the holder at (0, 2.75, 1.75), turned by 0 to 360° and times 1
    // to 1.5.
    let EffectDetail::Spawn(seed) = read("minibloom_spawn_seed").effect.unwrap().detail else {
        panic!("not a spawner")
    };
    let thrown = tables::RandomVelocity {
        offset: [0.0, 2.0, 0.0],
        velocity: [0.0, 2.75, 1.75],
        factor: [1.0, 1.5],
        yaw: [0.0, 360.0],
    };
    assert_eq!(seed.random, Some(thrown));
    // The class gem's: Empowered Growth's begin (slot type 3) puts the 12 s aura on, transient.
    let gem = trigger("chloromancer_gatling_spawner");
    let begin = (gem.on_begin, gem.cooldown, gem.applies.transient);
    assert_eq!(begin, (3, 40.0, true));
    assert_eq!(
        gem.applies.effect,
        "abilities/chloromancer/gem/empowered_healing_aoe"
    );
    let pulse = |path: &str| {
        let prefab = read(path);
        let finder = prefab.finder.clone().expect(path);
        match prefab.effect.expect(path) {
            tables::Effect {
                base,
                detail: EffectDetail::Pulse(pulse),
                ..
            } => (base.duration, pulse.period, pulse.delay, finder),
            other => panic!("{path}: {other:?}"),
        }
    };
    let finds = |finder: &tables::Finder| (finder.filter.clone(), finder.count, finder.shape);
    let sphere = |radius| Some(MeleeShape::Sphere { radius });
    // The lasher's aura: 10 s, every 0.8 s from its start, at most 16 foes within 5.
    let (life, period, delay, finder) = pulse("seedling_lasher_effect_bulb_fullhealth_aoe");
    assert_eq!((life, period, delay), (10.0, 0.8, 0.0));
    assert_eq!(finds(&finder), ("Hostile".into(), 16, sphere(5.0)));
    // The gem's: 12 s, every 1.5 s from 1 s on, at most 5 friends within 7.
    let (life, period, delay, finder) = pulse("gem/empowered_healing_aoe");
    assert_eq!((life, period, delay), (12.0, 1.5, 1.0));
    assert_eq!(finds(&finder), ("Friendly".into(), 5, sphere(7.0)));
}

#[test]
fn the_chloromancers_plants_are_creatures_that_start_at_1_of_100_and_grow_and_cap_by_their_prefabs()
{
    let (install, _, prefabs) = require_tables!();
    let read = |path: &str| {
        let path = format!("abilities/chloromancer/{path}");
        let data = install.read(&format!("prefabs/{path}.binfab")).unwrap();
        Prefab::read(&path, &data).unwrap_or_else(|| panic!("{path}"))
    };
    // (prefab, brain, 0x2E f4, the cap and its radius, its slot 0's ability)
    let plants = [
        (
            "chloromancer_gatling_plant",
            "turret",
            0.15,
            3,
            Some("chloromancer_gatling_effect_shoot"),
        ),
        ("seedling_lasher_effect_bulb", "immobile", 0.17, 2, None),
        ("seedling_effect_flower", "immobile", 0.2, 4, None),
    ];
    for (path, brain, scale, cap, shoot) in plants {
        let plant = read(path);
        let behaviour = plant.behaviour.as_ref().map(|b| b.class.as_str());
        assert_eq!(
            (plant.health, plant.max_health(), behaviour),
            (Some(1.0), Some(100.0), Some(brain))
        );
        assert_eq!(
            (plant.scale, plant.bounds, plant.slots),
            (Some(scale), Some([0.5; 3]), Some(16))
        );
        let capsule = plant.rigid_body.and_then(|body| body.capsule).unwrap();
        assert_eq!((capsule.radius, capsule.height), (1.0, 1.0));
        let area = plant.area_cap.clone().unwrap();
        assert_eq!(
            (area.count, area.radius, area.same_owner, area.tag.as_str()),
            (cap, 10.0, true, "")
        );
        let first = plant.sequences.first().map(|s| s.abilities[0].clone());
        assert_eq!(
            first,
            shoot.map(|shoot| format!("abilities/chloromancer/{shoot}")),
            "{path}"
        );
    }
    // The gatling's turret: reach 12, a pick every 2 s, an action time of 6 s, its shot gated by
    // its full spawner's tag; its shots the eleven of its `ability_breath`, from its `VFX_spawn`.
    let gatling = read("chloromancer_gatling_plant");
    let turret = gatling.behaviour.as_ref().unwrap();
    assert_eq!((turret.reach, turret.give_up), (12.0, 2.0));
    assert_eq!(gatling.action_time, Some(6.0));
    let gate = tables::Condition::Tags(vec!["chloromancergatlingfullheal".into()]);
    assert_eq!(gatling.sequences[0].condition, Some(gate));
    let shots = tables::CreatureShots::load(install, prefabs);
    let shoot = "abilities/chloromancer/chloromancer_gatling_effect_shoot";
    let times = shots.get(&gatling.path, shoot).unwrap();
    let at: Vec<f32> = times.shots.iter().map(|shot| shot.time).collect();
    let expected = [
        0.567, 0.7, 0.833, 0.967, 1.1, 1.233, 1.367, 1.5, 1.667, 1.867, 2.067,
    ];
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    assert!(
        at.len() == 11 && at.iter().zip(expected).all(|(a, b)| near(*a, b)),
        "{at:?}"
    );
    assert!(near(times.duration, 2.667), "{}", times.duration);
    let [x, y, z] = times.shots[0].origin;
    assert!(
        near(x, 0.0) && near(y, 0.956) && near(z, 1.979),
        "{x} {y} {z}"
    );
    // The scale they share: 1 to 3 times over their health share, from 1.
    let EffectDetail::Scale(growth) = read("seedling_effect_scale").effect.unwrap().detail else {
        panic!("seedling_effect_scale");
    };
    assert_eq!(
        (growth.scale, growth.share, growth.factor),
        ([1.0, 3.0], [0.0, 1.0], 1.0)
    );
    // The lasher bulb, full, plays its `spin_begin`, whose `hit_begin` puts its aura on it at
    // 0.333 s and every 0.333 s after.
    let spin = read("seedling_lasher_effect_bulb_fullhealth_animation");
    let play = tables::PlayAnimation {
        mode: tables::GRAPH_MODE,
        state: "spin_begin".into(),
    };
    assert_eq!(spin.effect.unwrap().detail, EffectDetail::Animation(play));
    let bulb = read("seedling_lasher_effect_bulb");
    let aura = "abilities/chloromancer/seedling_lasher_effect_bulb_fullhealth_aoe";
    let key = tables::TextKey {
        key: "hit_begin".into(),
        effect: aura.into(),
    };
    assert_eq!(bulb.text_keys, [key]);
    let keys = tables::CreatureKeys::load(install, prefabs);
    let times = keys.get(&bulb.path, "spin_begin").unwrap();
    let at: Vec<(f32, &str)> = (0..3).filter_map(|n| times.nth(n)).collect();
    assert!(
        at.iter()
            .zip([0.333, 0.667, 1.0])
            .all(|((a, key), b)| near(*a, b) && *key == "hit_begin"),
        "{at:?}"
    );
}
