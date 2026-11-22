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
use trove_content::tables::{
    AbilityUses, Condition, EffectDetail, MeleeShape, Prefab, Prefabs, UseKind,
};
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
    assert!(!summon.weapon);
    // Faerie Dance arms its staves with the caster's weapon (0x16E f8).
    let dance = uses
        .get("abilities/trickster/summon_turrets")
        .expect("held");
    assert!(matches!(&dance.kind, UseKind::Summon(summon) if summon.weapon));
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
        assert!(intercept.removes && intercept.own_caster && intercept.cast && intercept.sourced);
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
    let (install, uses, effects) = require_tables!();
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
    // The ice mage's abilities the mods' swap adds are read but not ready: a channel 0x184 that
    // spends health a tick (f23).
    let mods = uses
        .get("abilities/mods_02/icemage/primaryability_aoe_ability")
        .expect("swapped onto the ice mage's bar");
    assert!(
        uses.class_abilities("icemage")
            .any(|path| path == mods.path.as_str())
    );
    assert!(!uses.engine_ready(&mods.path));
    // The gunslinger's charged shots by key: percent, speed and energy, after f8 (gunslinger step
    // GS2).
    let charged = |name: &str| {
        let path = format!("abilities/gunslinger/revamp/{name}");
        let Some(UseKind::Charged(charged)) = uses.get(&path).map(|held| &held.kind) else {
            panic!("{path}: no 0xBE")
        };
        let tiers = charged.tiers.iter();
        let tiers = tiers.map(|(key, tier)| (*key, tier.percent, tier.speed, tier.energy));
        (charged.full, tiers.collect::<Vec<_>>())
    };
    let tiers = |energy| {
        vec![
            (0, 0.0, 20.0, energy),
            (1, 40.0, 35.0, energy),
            (2, 100.0, 150.0, energy),
        ]
    };
    assert_eq!(charged("charge_shot_normal"), (0.85, tiers(40.0)));
    let mut free = tiers(0.0);
    free[1].1 = 50.0;
    assert_eq!(charged("charge_shot_full_charge"), (0.0, free));
    // Lucky Shot's proc blocked by four tags, its execute at 35 % and its dodge's removal of
    // both slow falls (gunslinger step GS4).
    let detail = |name: &str| {
        let path = format!("abilities/gunslinger/revamp/{name}");
        let effect = effects.get(&path).and_then(|found| found.effect.as_ref());
        effect.map(|effect| effect.detail.clone()).expect(name)
    };
    let EffectDetail::Trigger(proc) = detail("passive_instant_charge_shot_proc") else {
        panic!("no proc")
    };
    assert_eq!(
        (proc.chance, proc.cooldown, proc.blocked_tags.len()),
        (0.2, 5.0, 4)
    );
    let EffectDetail::Trigger(snipe) = detail("charge_shot_snipe_effect") else {
        panic!("no execute")
    };
    let execute = (
        snipe.on_low_victim,
        snipe.health_share,
        snipe.dealt_tag.as_str(),
    );
    assert_eq!(execute, (true, 0.35, "snipershot_damage"));
    assert!(proc.unread.is_empty() && snipe.unread.is_empty() && !snipe.on_holder);
    let EffectDetail::Remove(remove) = detail("slowfall_effect_dodge_remove") else {
        panic!("no removal")
    };
    let falls = [
        "basic_shoot_bullet_effect_slowfall",
        "blast_jump_effect_slowfall",
    ];
    let falls = falls.map(|name| format!("abilities/gunslinger/revamp/{name}"));
    assert!(remove.paths == falls && remove.tags.is_empty());
    // With its swap, f16 false beside f2, the passive is ready (gunslinger step GS5).
    assert!(uses.engine_ready("abilities/gunslinger/revamp/passive_instant_charge_shot"));
    // Blast Jump's leap is ready; the lunar lancer's, with f18 and a gain, is too since its step
    // LL1 (gunslinger step GS6).
    let leap = |path: &str| match uses.get(path).map(|held| &held.kind) {
        Some(UseKind::BlastLeap(leap)) => leap.clone(),
        other => panic!("{path}: {other:?}"),
    };
    let jump = leap("abilities/gunslinger/revamp/blast_jump");
    let read = (jump.explosion.as_str(), jump.delay, jump.cost, jump.lift);
    let explosion = "abilities/gunslinger/revamp/blast_jump_explosion";
    assert_eq!(read, (explosion, 0.466_667, 65, 20.0));
    assert_eq!((jump.cast_modifiers.len(), jump.effects.len()), (1, 1));
    assert!(uses.engine_ready("abilities/gunslinger/revamp/blast_jump"));
    let lunar = "abilities/lunarlancer/revamp/lunar_leap";
    let gains = leap(lunar);
    assert!(gains.pays_always && gains.cost == -13 && !gains.unknown() && uses.engine_ready(lunar));
    // The bounce-bomb ball's jump (f6 0, f15, f17) reads as one it could run, but the table holds
    // no conveyance's 0xC8: only a conveyance's launchers run.
    let bounce = "abilities/mount/ball_bouncebomb_jump";
    let file = format!("prefabs/{bounce}.binfab");
    let data = install.read(&file).expect(bounce);
    let read = tables::AbilityUse::read(bounce, &data).map(|held| held.kind);
    assert!(matches!(read, Some(UseKind::BlastLeap(leap)) if !leap.unknown()));
    assert!(uses.get(bounce).is_none());
    assert!(uses.len() > 100, "{} abilities", uses.len());
    // A player's held channel (the Dracolyte's step DR1): both flames are ready and start at their
    // state's `start_fire` on their own rig, the buffed one on the dragon's; the listed classes hold
    // no ready one, and the other classes' it turns ready are printed.
    let channels = tables::ClassChannels::load(install, uses, effects).expect("channels");
    for (name, set) in [
        ("basic_attack_normal", "dracolyte.gsf"),
        ("basic_attack_buffed", "dracolyte_ultimate.gsf"),
    ] {
        let path = format!("abilities/dracolyte/{name}");
        let Some(UseKind::Channel(channel)) = uses.get(&path).map(|held| &held.kind) else {
            panic!("{path}: no 0x184")
        };
        assert!(uses.engine_ready(&path), "{path}");
        let posed = channels.get(&path, set).expect("posed");
        let start = channel.start(posed);
        eprintln!(
            "{name} on {set}: {} bone {:?}, {:.3} s, start_fire at {start:?}, events {:?}",
            posed.animation, posed.bone, posed.duration, posed.events
        );
        assert!(start.is_some(), "{name}: no start event on {set}");
    }
    for (rig, why) in &channels.skipped {
        eprintln!("a channel not posed: {} on {}: {why}", rig.ability, rig.set);
    }
    let listed = [
        "icemage",
        "chloromancer",
        "adventurer",
        "neonninja",
        "gunslinger",
    ];
    let held: Vec<&str> = (uses.iter())
        .filter(|held| matches!(held.kind, UseKind::Channel(_)) && uses.engine_ready(&held.path))
        .map(|held| held.path.as_str())
        .collect();
    let of = |class: &str| uses.class_abilities(class).collect::<BTreeSet<_>>();
    let listed_held: Vec<&&str> = (held.iter())
        .filter(|path| listed.iter().any(|class| of(class).contains(**path)))
        .collect();
    assert!(listed_held.is_empty(), "{listed_held:?}");
    let others: Vec<&&str> = (held.iter())
        .filter(|path| !path.starts_with("abilities/dracolyte/"))
        .collect();
    eprintln!("held channels ready beside the Dracolyte's: {others:?}");
    let unready = (uses.iter()).filter(|held| matches!(held.kind, UseKind::Channel(_)));
    for held in unready.filter(|held| !uses.engine_ready(&held.path)) {
        let ready = uses.readiness(&held.path).expect("held");
        let unknown: Vec<String> = ready.unknown().map(|kind| format!("{kind:#x}")).collect();
        eprintln!(
            "a held channel not ready: {}: kinds {unknown:?}, unread {:?}, classes {:?}",
            held.path, ready.unread, ready.unknown_classes
        );
    }
    // Fireborn (the Dracolyte's step DR3): its triggers' f20 reads, so it is ready, and the
    // converter they apply reads its filter; no listed class reaches a trigger with f20, and the
    // abilities f20 turns ready are printed.
    let passive = "abilities/dracolyte/passive_master_buff";
    assert!(uses.engine_ready(passive), "{:?}", uses.readiness(passive));
    let ice = effects.get("abilities/dracolyte/passive_effect_convert_ice");
    let Some(EffectDetail::Convert(ice)) = ice.and_then(|ice| Some(&ice.effect.as_ref()?.detail))
    else {
        panic!("the converter does not read")
    };
    let read = (&ice.kinds, ice.supported, ice.refused_flags, ice.lasts);
    assert_eq!(read, (&[vec![102], vec![]], false, 2, Some(20.0)));
    let removes = |path: &str| {
        let reach = effects
            .reach(uses.get(path).expect("held").reaches())
            .prefabs;
        let mut details = reach.into_iter().flat_map(|prefab| {
            let own = prefab.effect.iter().map(|effect| &effect.detail);
            own.chain(prefab.inline_details())
        });
        details.any(|detail| matches!(detail, EffectDetail::Trigger(t) if t.removes_at_end))
    };
    let listed_removing: Vec<&str> = (listed.iter())
        .flat_map(|class| uses.class_abilities(class))
        .filter(|path| removes(path))
        .collect();
    assert!(listed_removing.is_empty(), "{listed_removing:?}");
    let turned: Vec<&str> = (uses.iter())
        .filter(|held| removes(&held.path) && uses.engine_ready(&held.path))
        .map(|held| held.path.as_str())
        .collect();
    assert!(turned.contains(&passive), "{turned:?}");
    eprintln!("abilities ready with a trigger's f20: {turned:?}");
    // Spit Fire (the Dracolyte's step DR5): its breath reads two tiers and is ready, its shot's
    // prestige nova cut from its chain by its tag; no listed class reaches a `setnone` or a cut,
    // and the abilities they turn ready are printed.
    let spit = uses.get("abilities/dracolyte/dragon").expect("Spit Fire");
    let UseKind::Breath(breath) = &spit.kind else {
        panic!("{}: no 0x198", spit.path)
    };
    let tiers = breath.tiers.iter();
    let tiers: Vec<_> = tiers
        .map(|(key, t)| (*key, t.need, t.shot.as_str(), t.speed))
        .collect();
    let shot = "abilities/dracolyte/dragon_effect_shot_2";
    assert_eq!(tiers, [(0, 0.0, "", 0.0), (1, 3.0, shot, 60.0)]);
    assert_eq!((breath.fuel_type, breath.spend), (1, -1.0));
    assert!(
        uses.engine_ready(&spit.path),
        "{:?}",
        uses.readiness(&spit.path)
    );
    let cut: Vec<&str> = (effects.reach(spit.reaches()).cut.iter())
        .map(|prefab| prefab.path.as_str())
        .collect();
    assert_eq!(cut, ["abilities/mods_02/dracolyte/primaryability_nova"]);
    let gated = |path: &str| {
        let reach = effects.reach(uses.get(path).expect("held").reaches());
        reach.prefabs.iter().any(|prefab| sets_none(prefab)) || !reach.cut.is_empty()
    };
    let listed_gated: Vec<&str> = (listed.iter())
        .flat_map(|class| uses.class_abilities(class))
        .filter(|path| gated(path))
        .collect();
    assert!(listed_gated.is_empty(), "{listed_gated:?}");
    let (ready, unready): (Vec<&str>, Vec<&str>) = (uses.iter())
        .filter(|held| gated(&held.path))
        .map(|held| held.path.as_str())
        .partition(|path| uses.engine_ready(path));
    eprintln!("behind a `setnone` or a cut, ready {ready:?}, not ready {unready:?}");
    // Spit Fire and the prestige ring's copy, which only that ring's swap puts on a bar, the
    // install's breaths; since the Tomb Raiser's step TR9 its beams and their prestige copy too,
    // whose leeches `setnone` gates by zone (its class listed since TR12), and since the
    // Revenant's step RV1 its stab, Bash and gem Bash, whose leeches of every hit are gated so,
    // and since its step RV5 its passive, whose spawner `setnone` gates by its cooldown's tag;
    // since candybarbarian step CB1 the unlisted Shadow Hunter's passive, its drop personal; and
    // since piratelord step PC2 the unlisted First Mate and its gem's, whose upgrades tag the
    // owner unless `setnone` finds the turret's own `cannon_track_upgrades`.
    let nova = "abilities/mods_02/dracolyte/primaryability_nova_ability";
    let setnone_gated = [
        "abilities/mods_02/tombraiser/basicattack_360_ability",
        "abilities/piratelord/cannon",
        "abilities/piratelord/cannon_bomb",
        "abilities/shadowhunter/revamp/passive_shadowwhispers",
        "abilities/spirittank/active_smash",
        "abilities/spirittank/active_smash_dot",
        "abilities/spirittank/basic_melee",
        "abilities/spirittank/passive_spiritcharge",
        "abilities/tombraiser/basic_attack_ghost",
        "abilities/tombraiser/basic_attack_normal",
    ];
    assert_eq!(
        ready,
        [&[spit.path.as_str(), nova][..], &setnone_gated].concat()
    );
    let breaths: Vec<&str> = (uses.iter())
        .filter(|held| matches!(held.kind, UseKind::Breath(_)))
        .map(|held| held.path.as_str())
        .collect();
    assert_eq!(breaths, ready[..2]);
    // Avatar of Flame (the Dracolyte's step DR7): its polymorph reads, so it is ready; of the
    // install's polymorphs the engine runs, its own, the dino tamer's mount's and the Lunar
    // Lancer's two, no listed class reaches the dragon's, and the abilities and the mobs' brain
    // uses that reach it are printed.
    let avatar = "abilities/dracolyte/dragonman";
    assert!(uses.engine_ready(avatar), "{:?}", uses.readiness(avatar));
    let runs = |prefab: &&Prefab| prefab.polymorph().is_some_and(|form| !form.unread);
    let forms: Vec<&Prefab> = effects.iter().filter(runs).collect();
    let form = forms
        .iter()
        .map(|prefab| (prefab.path.as_str(), prefab.polymorph()));
    let dragon = tables::Polymorph {
        animations: "dracolyte_ultimate.gsf".to_owned(),
        skeleton: "dracolyte_ultimate.skeleton.gr2".to_owned(),
        costume: "dracolyte_ultimate.skeleton.gr2".to_owned(),
        hides: true,
        footsteps: 3,
        unread: false,
    };
    let own = "abilities/dracolyte/dragonman_effect_polymorph";
    let form: Vec<_> = form.collect();
    let paths: Vec<&str> = form.iter().map(|(path, _)| *path).collect();
    let lancer = "abilities/lunarlancer/madness_effect_polymorph";
    let revamp = "abilities/lunarlancer/revamp/madness_effect_polymorph";
    let mount = "abilities/dinotamer/dinomount_effect_polymorph";
    assert_eq!(paths, [mount, own, lancer, revamp]);
    assert!(form.contains(&(own, Some(&dragon))));
    let reaching = |path: &str| {
        let reach = effects.reach(uses.get(path).expect("held").reaches());
        reach.prefabs.iter().any(|prefab| prefab.path == own)
    };
    let listed_forms: Vec<&str> = (listed.iter())
        .flat_map(|class| uses.class_abilities(class))
        .filter(|path| reaching(path))
        .collect();
    assert!(listed_forms.is_empty(), "{listed_forms:?}");
    let formed: Vec<&str> = (uses.iter())
        .filter(|held| reaching(&held.path))
        .map(|held| held.path.as_str())
        .collect();
    eprintln!("abilities that reach the polymorph the engine runs: {formed:?}");
    let brain_uses: BTreeSet<&str> = (effects.iter())
        .flat_map(|prefab| prefab.sequences.iter().flat_map(|s| &s.abilities))
        .map(String::as_str)
        .collect();
    let mob_formed: Vec<&&str> = (brain_uses.iter())
        .filter(|path| {
            effects
                .reach(vec![**path])
                .prefabs
                .iter()
                .any(|p| p.path == own)
        })
        .filter(|path| tables::Readiness::of_brain_use(path, effects).chain_ready())
        .collect();
    eprintln!("brain uses that reach the polymorph, ready {mob_formed:?}");
    // The gem's minion (the Dracolyte's step DR10): its walker's channel and its drain run, so
    // `idol_bomb2` is ready, and its flame starts at its state's `start_fire` on the dragon rig; no
    // listed class reaches a drain or a walker's channel, and the abilities and the mobs' brain
    // uses they turn ready are printed.
    let gem = "abilities/dracolyte/idol_bomb2";
    assert!(uses.engine_ready(gem), "{:?}", uses.readiness(gem));
    let minion = "abilities/dracolyte/idol_bomb2_effect_minion";
    let flame = "abilities/dracolyte/idol_bomb2_effect_minion_flamethrower";
    let swings = tables::CreatureSwings::load(install, uses, effects, &[]);
    let posed = swings.get(minion, flame).expect("the minion's flame posed");
    let channel = (effects.get(flame).and_then(|flame| flame.channel.clone())).expect("0x184");
    let start = channel.start(posed);
    eprintln!(
        "the minion's flame: {} bone {:?}, {:.3} s, start_fire at {start:?}, released at {:.3} s, \
         events {:?}",
        posed.animation,
        posed.bone,
        posed.duration,
        channel.release(posed),
        posed.events
    );
    assert!(start.is_some_and(|start| start < channel.release(posed)));
    let drain = effects.get("abilities/dracolyte/idol_bomb2_effect_minion_lifetime_short");
    let drain = drain.and_then(|drain| Some(&drain.effect.as_ref()?.detail));
    let Some(EffectDetail::Drain(drain)) = drain else {
        panic!("no drain: {drain:?}")
    };
    assert_eq!(
        (drain.period, drain.taken(100.0), drain.energy),
        (1.0, 8.0, (0, 0.0, false))
    );
    let drains_or_channels = |start: Vec<&str>| {
        let reach = effects.reach(start).prefabs;
        reach.iter().any(|prefab| {
            let walks = prefab
                .behaviour
                .as_ref()
                .is_some_and(tables::Behaviour::walks);
            let channels = (prefab.sequences.iter().flat_map(|s| &s.abilities))
                .any(|used| effects.get(used).is_some_and(|used| used.channel.is_some()));
            matches!(&prefab.effect, Some(e) if matches!(e.detail, EffectDetail::Drain(_)))
                || (walks && channels)
        })
    };
    let listed_drains: Vec<&str> = (listed.iter())
        .flat_map(|class| uses.class_abilities(class))
        .filter(|path| drains_or_channels(uses.get(path).expect("held").reaches()))
        .collect();
    assert!(listed_drains.is_empty(), "{listed_drains:?}");
    let (ready, unready): (Vec<&str>, Vec<&str>) = (uses.iter())
        .filter(|held| drains_or_channels(held.reaches()))
        .map(|held| held.path.as_str())
        .partition(|path| uses.engine_ready(path));
    eprintln!("abilities reaching a drain or a walker's channel: ready {ready:?}, not {unready:?}");
    let mob_ready: Vec<&&str> = (brain_uses.iter())
        .filter(|path| drains_or_channels(vec![**path]))
        .filter(|path| tables::Readiness::of_brain_use(path, effects).chain_ready())
        .collect();
    eprintln!("brain uses reaching a drain or a walker's channel, ready {mob_ready:?}");
}

/// Whether `prefab` holds a `setnone` in its requirements, its brain's sequences or its phases.
fn sets_none(prefab: &Prefab) -> bool {
    (prefab.conditions()).any(|condition| matches!(condition, Condition::SetNone(_)))
}

/// Whether `prefab` holds a condition the Tomb Raiser's step TR1 reads, at any depth: a
/// `setall`, `ZoneTag`, `WorldType` or `fuel`.
fn tests_chain_conditions(prefab: &Prefab) -> bool {
    let mut conditions: Vec<&Condition> = prefab.conditions().collect();
    while let Some(condition) = conditions.pop() {
        match condition {
            Condition::SetAll(_)
            | Condition::ZoneTag(_)
            | Condition::WorldType { .. }
            | Condition::Fuel { .. } => return true,
            Condition::SetNone(inner) => conditions.extend(inner),
            _ => {}
        }
    }
    false
}

/// The Tomb Raiser's step TR1: the passive's skeleton gate reads `setall[WorldType, fuel]` and the
/// beams' leeches `ZoneTag`; no listed class reaches one of the four but behind a tag no ability
/// gives, so none plays differently, and the abilities and the mobs' brain uses that reach one are
/// printed, ready and not.
#[test]
fn the_chain_conditions_read_and_no_listed_class_reaches_one() {
    let (_, uses, effects) = require_tables!();
    let gate = effects
        .get("abilities/tombraiser/passive_soulbuff_spawn_minion_splitter")
        .and_then(|prefab| prefab.requirements.clone())
        .expect("the passive's skeleton gate");
    let deny = Condition::WorldType {
        only: Vec::new(),
        never: vec![11, 10, 15],
    };
    let under_six = Condition::Fuel {
        kind: 1,
        low: 0.0,
        high: 5.0,
        mode: 2,
    };
    assert_eq!(gate.conditions, [Condition::SetAll(vec![deny, under_six])]);
    let leech = effects.get("abilities/tombraiser/basic_attack_normal_effect_spawn");
    let leech = leech.and_then(|prefab| prefab.requirements.clone());
    let Some(Condition::SetNone(zoned)) = leech.map(|gate| gate.conditions[0].clone()) else {
        panic!("the beam's leech gate")
    };
    assert!(matches!(&zoned[..], [Condition::ZoneTag(tags)] if tags.len() == 4));
    let reaching = |start: Vec<&str>| {
        let reach = effects.reach(start).prefabs;
        reach.iter().any(|prefab| tests_chain_conditions(prefab))
    };
    let listed = [
        "icemage",
        "chloromancer",
        "adventurer",
        "neonninja",
        "gunslinger",
        "dracolyte",
        "knight",
    ];
    let listed_reaching: Vec<&str> = (listed.iter())
        .flat_map(|class| uses.class_abilities(class))
        .filter(|path| reaching(uses.get(path).expect("held").reaches()))
        .collect();
    // But the Boomeranger's urn, whose overstuffed mark pairs a `WorldType` with its prestige
    // ring's tag, which no ability gives: it stays off as before.
    assert_eq!(
        listed_reaching,
        ["abilities/adventurer/revamp/random_throw"]
    );
    let mark = effects.get("abilities/mods_01/adventurer/overstuffed_effect_spawn_random_rank_01");
    let ring = Condition::Tags(vec!["overstuffedringmod".to_owned()]);
    assert!(mark.is_some_and(|mark| mark.conditions().any(|held| *held == ring)));
    let gives = |prefab: &&Prefab| prefab.tags.iter().any(|tag| tag == "overstuffedringmod");
    let tagging: Vec<&str> = (uses.iter())
        .filter(|held| effects.reach(held.reaches()).prefabs.iter().any(gives))
        .map(|held| held.path.as_str())
        .collect();
    assert!(tagging.is_empty(), "{tagging:?}");
    let (ready, unready): (Vec<&str>, Vec<&str>) = (uses.iter())
        .filter(|held| reaching(held.reaches()))
        .map(|held| held.path.as_str())
        .partition(|path| uses.engine_ready(path));
    eprintln!("abilities reaching a chain condition: ready {ready:?}, not {unready:?}");
    let brain_uses: BTreeSet<&str> = (effects.iter())
        .flat_map(|prefab| prefab.sequences.iter().flat_map(|s| &s.abilities))
        .map(String::as_str)
        .collect();
    let mob_ready: Vec<&&str> = (brain_uses.iter())
        .filter(|path| reaching(vec![**path]))
        .filter(|path| tables::Readiness::of_brain_use(path, effects).chain_ready())
        .collect();
    eprintln!("brain uses reaching a chain condition, ready {mob_ready:?}");
}

/// The 0x5C of `prefab`, if it is one, and its life, f4 × f25 seconds, `None` for one that never
/// ends.
fn list_of(prefab: &Prefab) -> Option<(&tables::ApplyEffects, Option<f32>)> {
    let effect = prefab.effect.as_ref()?;
    let EffectDetail::Apply(list) = &effect.detail else {
        return None;
    };
    let life = (effect.base.duration >= 0.0).then_some(effect.base.duration * effect.base.factor);
    Some((list, life))
}

/// The Tomb Raiser's step TR2: ghost form ends by its s1.f7 and Bonetourage's splitter waits its
/// s1.f10; no listed class reaches a 0x5C with an s1.f7, so no listed ready set changes. Pinned:
/// the held lists a ready listed ability or gem reaches, whose refresh now applies them again, and
/// that no ready brain use reaches one. Printed: the mobs' brain uses whose delayed lists move (a
/// one-shot one's from its end to its f10, a held one's from its add), every 0x5C of the install
/// whose list so moves, and the listed abilities and the gems whose lists now wait or refresh.
#[test]
fn delays_refreshes_and_f7_ends_move_only_the_printed_chains() {
    let (install, uses, effects) = require_tables!();
    let raiser = |name: &str| {
        let found = effects.get(&format!("abilities/tombraiser/{name}"));
        found.and_then(list_of).expect(name)
    };
    let (ghost, _) = raiser("ghost_form_effect_spawn");
    assert!(ghost.held && ghost.field_7 == ["abilities/tombraiser/ghost_form_effect_energy_drain"]);
    let (splitter, life) = raiser("primary_minionfuel_splitter_1");
    assert!(splitter.held && (splitter.delay - 0.1).abs() < 1e-6 && life == Some(1.0));
    let reached = |start: Vec<&str>| -> Vec<String> {
        let reach = effects.reach(start).prefabs;
        reach.iter().map(|prefab| prefab.path.clone()).collect()
    };
    let lists = |paths: &[String], pick: &dyn Fn(&tables::ApplyEffects, Option<f32>) -> bool| {
        (paths.iter())
            .filter(|path| {
                let found = effects.get(path).and_then(list_of);
                found.is_some_and(|(list, life)| pick(list, life))
            })
            .cloned()
            .collect::<Vec<String>>()
    };
    let moved = |list: &tables::ApplyEffects, life: Option<f32>| {
        list.delay > 0.0 && (list.held || life.is_none_or(|life| list.delay < f64::from(life)))
    };
    // A player's waited for nothing before.
    let delays = |list: &tables::ApplyEffects, _| list.delay > 0.0;
    let ends = |list: &tables::ApplyEffects, _| !list.field_7.is_empty();
    let held = |list: &tables::ApplyEffects, _| list.held && !list.effects.is_empty();
    let listed = [
        "icemage",
        "chloromancer",
        "adventurer",
        "neonninja",
        "gunslinger",
        "dracolyte",
        "knight",
    ];
    // The gems too, by the class each is bound to: troved wears a class's own alone
    // (`Registry::class_gems`), one of any class (-1) waits.
    let catalog = tables::ItemCatalog::load(install).expect("catalog");
    let gems = (catalog.under("")).filter_map(|item| Some((&item.path, item.gem.as_ref()?.class)));
    let gems: Vec<(&String, i64)> = gems.filter(|(path, _)| uses.get(path).is_some()).collect();
    let abilities = listed.iter().flat_map(|class| uses.class_abilities(class));
    let roots = abilities
        .map(|path| (path, None))
        .chain((gems.iter()).map(|(path, class)| (path.as_str(), Some(*class))));
    let (mut by_ends, mut moved_held) = (Vec::new(), BTreeSet::new());
    for (path, gem) in roots {
        let chain = reached(uses.get(path).expect("held").reaches());
        by_ends.extend(lists(&chain, &ends));
        let (waits, refreshed) = (lists(&chain, &delays), lists(&chain, &held));
        let ready = uses.engine_ready(path);
        if ready {
            moved_held.extend(waits.iter().chain(&refreshed).cloned());
        }
        let refreshed: Vec<_> = (refreshed.iter())
            .filter_map(|held| Some((held, effects.get(held).and_then(list_of)?)))
            .map(|(held, (list, life))| (held, life, &list.effects))
            .collect();
        if !waits.is_empty() || !refreshed.is_empty() {
            eprintln!(
                "{path} (gem class {gem:?}, ready {ready}): waits {waits:?}, held (life, list) \
                 {refreshed:?}"
            );
        }
    }
    assert!(by_ends.is_empty(), "{by_ends:?}");
    // Shadow Flip's, the gatlings' full heals' and Empowered Growth's, and the large battle
    // frenzy's since faetrickster step FT1, a gem of any class troved does not wear (the kill aura
    // is not ready).
    let chloromancer = |name: &str| format!("abilities/chloromancer/{name}");
    let moves = [
        chloromancer("big_effect_spawn_default"),
        chloromancer("chloromancer_gatling_effect_fullhealth_spawner"),
        chloromancer("ultimate/big_chloromancer_gatling_effect_fullhealth_spawner"),
        "abilities/gems/battle_frenzy_effect_spawner".to_owned(),
        "abilities/neonninja/shadow_flip_effect_spawn".to_owned(),
    ];
    assert!(moved_held.iter().eq(&moves), "{moved_held:?}");
    let brain_uses: BTreeSet<&str> = (effects.iter())
        .flat_map(|prefab| prefab.sequences.iter().flat_map(|s| &s.abilities))
        .map(String::as_str)
        .collect();
    let mob_waits: Vec<(&str, bool, Vec<String>)> = (brain_uses.iter())
        .map(|path| (*path, lists(&reached(vec![*path]), &moved)))
        .filter(|(_, waits)| !waits.is_empty())
        .map(|(path, waits)| {
            let ready = tables::Readiness::of_brain_use(path, effects).chain_ready();
            (path, ready, waits)
        })
        .collect();
    eprintln!("brain uses whose delayed lists move (path, ready, lists): {mob_waits:?}");
    let mob_held: Vec<(&str, Vec<String>)> = (brain_uses.iter())
        .filter(|path| tables::Readiness::of_brain_use(path, effects).chain_ready())
        .map(|path| (*path, lists(&reached(vec![*path]), &held)))
        .filter(|(_, refreshed)| !refreshed.is_empty())
        .collect();
    assert!(mob_held.is_empty(), "{mob_held:?}");
    let every: Vec<String> = effects.iter().map(|prefab| prefab.path.clone()).collect();
    eprintln!("every 0x5C whose list moves: {:?}", lists(&every, &moved));
    let (ready, unready): (Vec<&str>, Vec<&str>) = (uses.iter())
        .filter(|held| !lists(&reached(held.reaches()), &ends).is_empty())
        .map(|held| held.path.as_str())
        .partition(|path| uses.engine_ready(path));
    eprintln!("abilities reaching an s1.f7: ready {ready:?}, not {unready:?}");
}

/// The Tomb Raiser's step TR4: ghost form's drain takes 5 energy each 0.1 s and ends at under 1,
/// and readiness lets it; no ability but the Tomb Raiser's, the Solarion's and the lunar lancer's
/// reaches an energy drain, and readiness keeps no health drain off: no chain puts one on a
/// player or a mob. Printed: the abilities and brain uses this turns ready.
#[test]
fn energy_drains_run_and_health_drains_stay_off_players_and_mobs() {
    let (_, uses, effects) = require_tables!();
    let drain_of = |path: &str| match &effects.get(path)?.effect.as_ref()?.detail {
        EffectDetail::Drain(drain) => Some(*drain),
        _ => None,
    };
    let ghost = "abilities/tombraiser/ghost_form_effect_energy_drain";
    let drain = drain_of(ghost).expect("ghost form's drain");
    assert_eq!((drain.period, drain.energy), (0.1, (5, 0.0, true)));
    assert!(!drain.takes_health());
    let brain = effects
        .iter()
        .flat_map(|found| found.sequences.iter().flat_map(|s| &s.abilities));
    let brain = brain.map(|path| tables::Readiness::of_brain_use(path, effects));
    let items = uses
        .iter()
        .filter_map(|held| uses.readiness(&held.path).cloned());
    let unread = items.chain(brain).flat_map(|ready| ready.unread);
    let held_back: BTreeSet<String> = unread.filter(|path| drain_of(path).is_some()).collect();
    // None: the frenzy's, whose finder tests its owner in a set, is read since step TR5.
    assert!(held_back.is_empty(), "{held_back:?}");
    // Ghost form's, and those of two classes not listed.
    let takes_energy = |found: &&Prefab| drain_of(&found.path).is_some_and(|d| d.takes_energy());
    for held in uses.iter() {
        let reach = effects.reach(held.reaches()).prefabs;
        let unlisted = [
            "abilities/tombraiser/",
            "abilities/solarion/",
            "abilities/lunarlancer/",
        ];
        let listed = !unlisted.iter().any(|stem| held.path.starts_with(stem));
        assert!(!(listed && reach.iter().any(takes_energy)), "{}", held.path);
    }
    // The ready chains the old rule held back: a drain with energy, or one not on a minion's own
    // 0x140.
    let held_back_before = |reach: &[&Prefab]| {
        let own: BTreeSet<&str> = (reach.iter())
            .filter(|prefab| prefab.is_minion())
            .flat_map(|prefab| {
                prefab
                    .at_spawn
                    .iter()
                    .flat_map(|at_spawn| &at_spawn.effects)
            })
            .map(String::as_str)
            .collect();
        let before = |found: &&Prefab| {
            drain_of(&found.path)
                .is_some_and(|d| d.energy != (0, 0.0, false) || !own.contains(found.path.as_str()))
        };
        reach.iter().any(before)
    };
    let abilities = (uses.iter())
        .filter(|held| uses.engine_ready(&held.path))
        .filter(|held| held_back_before(&effects.reach(held.reaches()).prefabs))
        .map(|held| held.path.as_str());
    let brain_uses: BTreeSet<&str> = (effects.iter())
        .flat_map(|prefab| prefab.sequences.iter().flat_map(|s| &s.abilities))
        .map(String::as_str)
        .collect();
    let mobs = (brain_uses.into_iter())
        .filter(|path| tables::Readiness::of_brain_use(path, effects).chain_ready())
        .filter(|path| held_back_before(&effects.reach_mob([*path]).prefabs));
    let flipped: Vec<&str> = abilities.chain(mobs).collect();
    eprintln!("abilities and brain uses turned ready: {flipped:?}");
}

/// Whether `finder` held its chain off before the Tomb Raiser's step TR5: a `HasTag` in a set, or
/// with an owner test, or on a player's chain (`player`), or a `preventfiltertag` or `SetAny`.
fn held_off_before(finder: &tables::Finder, player: bool) -> bool {
    let nodes = finder.filter.nodes();
    let names = |names: &[&str]| nodes.iter().any(|node| names.contains(&node.name()));
    let set = matches!(finder.filter, tables::Filter::Set { .. });
    let tagged = names(&[tables::HAS_TAG]);
    (tagged && (set || player)) || finder.owned() || names(&[tables::PREVENT_FILTER_TAG, "SetAny"])
}

/// The Tomb Raiser's step TR5: its finders read their trees, its recount and its golem's absorb
/// test their owner, its find-owner finders take the players anywhere, and a 0x108 reads s2.f4.
/// No listed class's ready set changes and no ready brain use's 0x108 finds a friend. Printed:
/// the listed 0x108 whose found set may now hold their holder (s2.f4, pinned) or their chain's
/// player, and the abilities and brain uses this turns ready.
#[test]
fn finder_trees_read_and_move_only_the_printed_chains() {
    let (install, uses, effects) = require_tables!();
    let raiser = |name: &str| {
        let prefab = effects
            .get(&format!("abilities/tombraiser/{name}"))
            .expect(name);
        let pulse = match &prefab.effect.as_ref().expect(name).detail {
            EffectDetail::Pulse(pulse) => pulse.keeps_holder,
            other => panic!("{name}: {other:?}"),
        };
        (prefab.finder.clone().expect(name), pulse)
    };
    let tag = |tag: &str, owner| tables::Filter::Class {
        name: tables::HAS_TAG.to_owned(),
        tag: tag.to_owned(),
        owner,
    };
    let (recount, kept) = raiser("recount_dragonpower_spawner");
    let skellittle = tag("skellittle", tables::TagOwner::Searcher);
    assert!(recount.count == 3 && recount.owned() && !kept);
    assert_eq!(recount.filter, skellittle);
    let (frenzy, _) = raiser("primary_frenzy_spawner_1");
    let unpossessed = tables::Filter::Class {
        name: tables::PREVENT_FILTER_TAG.to_owned(),
        tag: "tombraiser_frenzy".to_owned(),
        owner: tables::TagOwner::Any,
    };
    let members = vec![skellittle, unpossessed];
    assert_eq!(frenzy.filter, tables::Filter::Set { all: true, members });
    let (absorb, _) = raiser("ultimate_minion_effect_minion_absorb_spawner");
    assert_eq!(
        absorb.filter,
        tag("tombraiser_frenzy", tables::TagOwner::Shared)
    );
    let (owner, _) = raiser("throw_minion_effect_find_owner");
    assert!(owner.everywhere && owner.shape.is_none() && owner.types == [0]);
    // The finders taking players anywhere, kind 0 over a `Chunk` f1: the Tomb Raiser's two.
    let anywhere = (effects.iter())
        .filter(|prefab| {
            (prefab.finder.as_ref()).is_some_and(|f| f.everywhere && f.shape.is_none())
        })
        .map(|prefab| prefab.path.as_str());
    let finds_owner = ["heal_minion", "throw_minion"]
        .map(|n| format!("abilities/tombraiser/{n}_effect_find_owner"));
    assert!(anywhere.eq(&finds_owner));
    let listed = [
        "icemage",
        "chloromancer",
        "adventurer",
        "neonninja",
        "gunslinger",
        "dracolyte",
        "knight",
    ];
    let catalog = tables::ItemCatalog::load(install).expect("catalog");
    let gems = (catalog.under("")).filter_map(|item| item.gem.as_ref().map(|_| item.path.as_str()));
    let gems: Vec<&str> = gems.filter(|path| uses.get(path).is_some()).collect();
    let reach_of = |held: &'static tables::AbilityUse| effects.reach(held.reaches()).prefabs;
    let before = |held: &'static tables::AbilityUse| {
        let found = reach_of(held)
            .into_iter()
            .filter_map(|prefab| prefab.finder.as_ref());
        held.finder
            .iter()
            .chain(found)
            .any(|finder| held_off_before(finder, true))
    };
    let mut flipped = Vec::new();
    for held in uses
        .iter()
        .filter(|held| uses.engine_ready(&held.path) && before(held))
    {
        let class = held.path.split('/').nth(1).unwrap_or_default();
        assert!(!listed.contains(&class), "{}", held.path);
        flipped.push(held.path.as_str());
    }
    let brain_uses: BTreeSet<&str> = (effects.iter())
        .flat_map(|prefab| prefab.sequences.iter().flat_map(|s| &s.abilities))
        .map(String::as_str)
        .collect();
    let mob_ready: Vec<&str> = (brain_uses.into_iter())
        .filter(|path| tables::Readiness::of_brain_use(path, effects).chain_ready())
        .collect();
    // Whether a 0x108 that brain use `path` reaches has a finder that `pick` takes.
    let mob_finds = |path: &str, pick: &dyn Fn(&tables::Finder) -> bool| {
        let reach = effects.reach_mob([path]).prefabs;
        reach.into_iter().any(|prefab| {
            let pulse = matches!(
                prefab.effect.as_ref().map(|e| &e.detail),
                Some(EffectDetail::Pulse(_))
            );
            pulse && prefab.finder.as_ref().is_some_and(pick)
        })
    };
    let mobs = (mob_ready.iter()).filter(|path| mob_finds(path, &|f| held_off_before(f, false)));
    flipped.extend(mobs);
    eprintln!("abilities and brain uses turned ready: {flipped:?}");
    // No filter, which passes every one, or a class but the hostile ones.
    let not_hostile = |finder: &tables::Finder| {
        let mut classes = finder.filters().peekable();
        classes.peek().is_none() || classes.any(|class| class != "Hostile" && class != "Hurtable")
    };
    let mob_friendly: Vec<&&str> = (mob_ready.iter())
        .filter(|path| mob_finds(path, &not_hostile))
        .collect();
    // No mob's: a ready brain use's 0x108 finders are all hostile ones.
    assert!(mob_friendly.is_empty(), "{mob_friendly:?}");
    // The listed 0x108 whose finder may pass their holder or their chain's player.
    let abilities = listed.iter().flat_map(|class| uses.class_abilities(class));
    let (mut kept, mut friendly) = (BTreeSet::new(), BTreeSet::new());
    for path in abilities.chain(gems) {
        for prefab in reach_of(uses.get(path).expect("held")) {
            let pulse = match prefab.effect.as_ref().map(|effect| &effect.detail) {
                Some(EffectDetail::Pulse(pulse)) => pulse,
                _ => continue,
            };
            let Some(finder) = &prefab.finder else {
                continue;
            };
            if not_hostile(finder) {
                friendly.insert(prefab.path.as_str());
                if pulse.keeps_holder {
                    kept.insert(prefab.path.as_str());
                }
            }
        }
    }
    eprintln!("listed 0x108 that may find their holder or their chain's player: {friendly:?}");
    let chloromancer = [
        "abilities/chloromancer/gem/empowered_healing_aoe",
        "abilities/chloromancer/seedling_effect_flower_fullhealth_aoe",
    ];
    assert!(kept.iter().eq(&chloromancer), "{kept:?}");
}

/// The Solarion's step SO6: the sort `EntityType` is read with its list, the Solarion gem's
/// finder's alone holds it, and no listed class's ready set changes. Printed: the abilities and
/// brain uses that reach it and run.
#[test]
fn the_entity_type_sort_reads_its_list_and_moves_only_the_printed_chains() {
    let (_, uses, effects) = require_tables!();
    let sorted = |finder: &tables::Finder| finder.sort == "EntityType";
    let holders: Vec<&Prefab> = (effects.iter())
        .filter(|prefab| prefab.finder.as_ref().is_some_and(sorted))
        .collect();
    let gem = "abilities/solarion/prismatic_burst_gem_finder";
    assert!(holders.iter().map(|prefab| prefab.path.as_str()).eq([gem]));
    assert_eq!(holders[0].finder.as_ref().expect(gem).sort_types, [44, 0]);
    let reaches = |prefabs: Vec<&Prefab>| {
        (prefabs.into_iter()).any(|prefab| prefab.finder.as_ref().is_some_and(sorted))
    };
    let listed = [
        "icemage",
        "chloromancer",
        "adventurer",
        "neonninja",
        "gunslinger",
        "dracolyte",
        "knight",
        "tombraiser",
    ];
    let mut ready = Vec::new();
    for held in uses.iter() {
        if reaches(effects.reach(held.reaches()).prefabs) {
            let class = held.path.split('/').nth(1).unwrap_or_default();
            assert!(!listed.contains(&class), "{}", held.path);
            if uses.engine_ready(&held.path) {
                ready.push(held.path.as_str());
            }
        }
    }
    let brain_uses: BTreeSet<&str> = (effects.iter())
        .flat_map(|prefab| prefab.sequences.iter().flat_map(|s| &s.abilities))
        .map(String::as_str)
        .collect();
    let mobs = (brain_uses.into_iter())
        .filter(|path| reaches(effects.reach_mob([*path]).prefabs))
        .filter(|path| tables::Readiness::of_brain_use(path, effects).chain_ready());
    ready.extend(mobs);
    eprintln!("abilities and brain uses reaching an EntityType sort that run: {ready:?}");
}

/// The Solarion's step SO7, read from the install: the taunts with a finder of their own, Solar
/// Flare's and an August 2022 NPC's, the flare's of its caster (f3 0) finding the phoenix; no
/// listed class reaches one, and the uses and brain uses reaching one that now run are printed.
#[test]
fn the_taunts_with_a_finder_run_and_move_only_the_printed_chains() {
    let (_, uses, effects) = require_tables!();
    let found = |prefab: &&Prefab| {
        let taunts =
            (prefab.effect.as_ref()).is_some_and(|e| matches!(e.detail, EffectDetail::Taunt(_)));
        taunts && prefab.finder.is_some()
    };
    let holders: Vec<&str> = (effects.iter().filter(found))
        .map(|prefab| prefab.path.as_str())
        .collect();
    let wolves = "abilities/npc/event/august2022/taunt_wolves_taunteffect";
    assert_eq!(holders, [wolves, "abilities/solarion/solar_flare_aggro"]);
    let flare = effects.get(holders[1]).expect("held");
    let taunt = tables::Taunt {
        taunter: tables::Taunt::OWNER,
    };
    assert_eq!(
        flare.effect.as_ref().map(|e| &e.detail),
        Some(&EffectDetail::Taunt(taunt))
    );
    let finder = flare.finder.as_ref().expect("its finder");
    let phoenix = tables::Filter::Class {
        name: "HasTag".into(),
        tag: "solarionminion".into(),
        owner: tables::TagOwner::Searcher,
    };
    assert_eq!(
        (finder.source.as_str(), &finder.types[..]),
        ("Chunk", &[44][..])
    );
    assert_eq!(
        (finder.shape, &finder.filter),
        (Some(MeleeShape::Sphere { radius: 25.0 }), &phoenix)
    );
    let reaches = |prefabs: Vec<&Prefab>| prefabs.iter().any(found);
    let listed = [
        "icemage",
        "chloromancer",
        "adventurer",
        "neonninja",
        "gunslinger",
        "dracolyte",
        "knight",
        "tombraiser",
    ];
    let mut ready = Vec::new();
    for held in uses.iter() {
        if reaches(effects.reach(held.reaches()).prefabs) {
            let class = held.path.split('/').nth(1).unwrap_or_default();
            assert!(!listed.contains(&class), "{}", held.path);
            if uses.engine_ready(&held.path) {
                ready.push(held.path.as_str());
            }
        }
    }
    let brain_uses: BTreeSet<&str> = (effects.iter())
        .flat_map(|prefab| prefab.sequences.iter().flat_map(|s| &s.abilities))
        .map(String::as_str)
        .collect();
    let mobs = (brain_uses.into_iter())
        .filter(|path| reaches(effects.reach_mob([*path]).prefabs))
        .filter(|path| tables::Readiness::of_brain_use(path, effects).chain_ready());
    ready.extend(mobs);
    eprintln!("abilities and brain uses reaching a taunt with a finder that run: {ready:?}");
}

/// The Solarion's step SO8: the minions the class abilities spawn whose 0x02 f6 is set, which
/// the mobs now fight unless they or their at-spawn effects hold `noaggro` or `nottargetable`.
/// Pinned: the listed classes' that turn hittable, the neon ninja's decoy, the Dracolyte's gem
/// minion and the Tomb Raiser's skeleton; their plants, the Boomeranger's creatures, the golem
/// and the banshee stay out; and no ready use of another class spawns one but the Solarion's
/// passive (its phoenix), the Lunar Lancer's gem passive, the Gunslinger's prestige mine and the
/// Dino Tamer's Dino Buddies.
/// Printed: the other classes' hittable minions. (Since piratelord step PC5 a lure is fought too,
/// the golem and the banshee among them: trove-world's print of that step.)
#[test]
fn the_minions_of_0x02_f6_turn_hittable_for_only_the_printed_classes() {
    let (_, uses, effects) = require_tables!();
    let listed = [
        "icemage",
        "chloromancer",
        "adventurer",
        "neonninja",
        "gunslinger",
        "dracolyte",
        "knight",
        "tombraiser",
    ];
    // Its tags and its at-spawn effects', as troved's `Sim::fought` reads them on it.
    let fought = |prefab: &Prefab| {
        let spawn = prefab.at_spawn.as_ref();
        let inline = spawn.into_iter().flat_map(|s| &s.inline);
        let held = spawn.into_iter().flat_map(|s| &s.effects);
        let worn = (inline.filter_map(|e| e.prefab.as_deref()))
            .chain(held.filter_map(|path| effects.get(path)));
        let tags: Vec<&String> = prefab
            .tags
            .iter()
            .chain(worn.flat_map(|e| &e.tags))
            .collect();
        let tagged = |tag: &str| tags.iter().any(|t| t.eq_ignore_ascii_case(tag));
        prefab.hittable && !tagged("noaggro") && !tagged("nottargetable")
    };
    let (mut hittable, mut out, mut others) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for held in uses.iter() {
        let class = held.path.split('/').nth(1).unwrap_or_default();
        let reach = effects.reach(held.reaches());
        for minion in (reach.prefabs.iter().chain(&reach.borne)).filter(|p| p.is_minion()) {
            let path = minion.path.as_str();
            if !listed.contains(&class) {
                if fought(minion) {
                    // The Solarion's passive runs since its phoenix drops nothing (step SO9),
                    // the Lunar Lancer's gem passive since its step LL4, its clone fought by mobs,
                    // and the Gunslinger's prestige mine, which no player holds, since the Shadow
                    // Hunter's step SH2 reads its gate's lower-case finder, and the Dino Tamer's
                    // two Dino Buddies since its step DT1, their dinos of 0x02 f6.
                    let passive = [
                        "abilities/solarion/passive",
                        "abilities/lunarlancer/revamp/madness_minion",
                        "abilities/mods_02/gunslinger/ability1_proximitymine_ability",
                        "abilities/dinotamer/meat_summon",
                        "abilities/dinotamer/ultimate/meat_summon",
                    ]
                    .contains(&held.path.as_str());
                    assert!(
                        passive || !uses.engine_ready(&held.path),
                        "{}: {path}",
                        held.path
                    );
                    others.insert(path);
                }
            } else if fought(minion) {
                hittable.insert(path);
            } else {
                out.insert(path);
            }
        }
    }
    let pinned = [
        "abilities/dracolyte/idol_bomb2_effect_minion",
        "abilities/neonninja/shadow_flip_effect_decoy",
        "abilities/tombraiser/throw_minion_effect_minion",
    ];
    assert!(hittable.iter().eq(&pinned), "{hittable:?}");
    for kept in [
        "abilities/adventurer/revamp/random_throw_effect_minion_phoenix",
        "abilities/chloromancer/seedling_effect_flower",
        "abilities/tombraiser/heal_minion_effect_minion",
        "abilities/tombraiser/ultimate_minion_effect_minion",
    ] {
        assert!(out.contains(kept), "{kept}");
    }
    eprintln!("other classes' hittable minions: {others:?}");
}

/// The Solarion's step SO9, read from the install: the minions only a player's 0x11A of f9 false
/// spawns are born `noloot`, and their 0x4E is read; the phoenix is one, and no listed class
/// reaches one holding a 0x4E. Printed: the listed classes' such minions, now told `noloot`; the
/// dealt triggers of each listed class whose tag the chains of what deals as itself hold (its
/// minions, and the holders of a 0x11A of f3 false, at most), or of none, which now hear those
/// hits, each with its cooldown and what it applies for how long; the damage over time its
/// minions' uses reach, whose ticks now land; and the other uses now ready.
#[test]
fn the_minions_of_f9_false_drop_nothing_and_their_hits_reach_only_the_printed_triggers() {
    let (_, uses, effects) = require_tables!();
    let listed = [
        "icemage",
        "chloromancer",
        "adventurer",
        "neonninja",
        "gunslinger",
        "dracolyte",
        "knight",
        "tombraiser",
    ];
    fn detail(prefab: &Prefab) -> Option<&EffectDetail> {
        prefab.effect.as_ref().map(|e| &e.detail)
    }
    // The minions only a 0x11A of f9 false in `reach` spawns, as the readiness reads them.
    let lootless = |reach: &tables::Reach<'_>| -> BTreeSet<String> {
        let spawned = |drops: bool| {
            (reach.prefabs.iter())
                .filter_map(move |prefab| match detail(prefab) {
                    Some(EffectDetail::Spawn(spawn)) if spawn.flags[1] == drops => {
                        Some(&spawn.prefabs)
                    }
                    _ => None,
                })
                .flatten()
        };
        let dropping: BTreeSet<&String> = spawned(true).collect();
        (spawned(false).filter(|path| !dropping.contains(path)))
            .filter(|path| effects.get(path).is_some_and(Prefab::is_minion))
            .cloned()
            .collect()
    };
    let tabled =
        |path: &String| (effects.get(path)).is_some_and(|p| p.has(tables::DROP_TABLE_COMPONENT));
    // A dealt trigger.
    fn hears(prefab: &Prefab) -> Option<(&str, &tables::Trigger)> {
        match prefab.effect.as_ref().map(|e| &e.detail) {
            Some(EffectDetail::Trigger(t)) if t.on_dealt || t.on_critical || t.on_low_victim => {
                Some((prefab.path.as_str(), t))
            }
            _ => None,
        }
    }
    let (mut told, mut ready) = (BTreeSet::new(), Vec::new());
    // Per listed class: the tags of the chains that deal as themselves, its dealt triggers, its
    // minions' DoTs.
    type Class<'a> = (
        Option<BTreeSet<&'a str>>,
        Vec<(&'a str, &'a tables::Trigger)>,
        BTreeSet<&'a str>,
    );
    let mut classes: BTreeMap<&str, Class<'_>> = BTreeMap::new();
    let mut phoenix = false;
    for held in uses.iter() {
        let class = held.path.split('/').nth(1).unwrap_or_default();
        let reach = effects.reach(held.reaches());
        let born = lootless(&reach);
        phoenix |= born.contains("abilities/solarion/familiar_phoenix");
        let read = born.iter().any(tabled);
        if !listed.contains(&class) {
            if read && uses.engine_ready(&held.path) {
                ready.push(held.path.as_str());
            }
            continue;
        }
        assert!(!read, "{}", held.path);
        told.extend(born);
        let (tags, triggers, ticks) = classes.entry(class).or_default();
        triggers.extend(reach.prefabs.iter().filter_map(|p| hears(p)));
        let mut dealers: Vec<&Prefab> = Vec::new();
        for &minion in (reach.prefabs.iter().chain(&reach.borne)).filter(|p| p.is_minion()) {
            let own = effects.reach(minion.brain_abilities()).prefabs;
            let dots = own
                .iter()
                .filter(|p| matches!(detail(p), Some(EffectDetail::Damage(_))));
            ticks.extend(dots.map(|p| p.path.as_str()));
            dealers.extend(own.into_iter().chain([minion]));
        }
        // A 0x11A of f3 false makes its holder its spawns' caster, which deals their hits as
        // itself: an ability entity's, or the player's own, which this cannot tell apart.
        let spawned: Vec<&str> = (reach.prefabs.iter().chain(&dealers))
            .filter_map(|p| match detail(p) {
                Some(EffectDetail::Spawn(spawn)) if !spawn.flags[0] => Some(&spawn.prefabs),
                _ => None,
            })
            .flatten()
            .map(String::as_str)
            .collect();
        if !spawned.is_empty() {
            dealers.extend(effects.reach(spawned).prefabs);
        }
        if !dealers.is_empty() {
            let chain = dealers.iter().flat_map(|p| &p.tags).map(String::as_str);
            tags.get_or_insert_default().extend(chain);
        }
    }
    assert!(phoenix);
    eprintln!("listed minions born noloot: {told:?}");
    for (class, (tags, triggers, ticks)) in &classes {
        let Some(tags) = tags else { continue };
        let reached = (triggers.iter())
            .filter(|(_, t)| t.dealt_tag.is_empty() || tags.contains(t.dealt_tag.as_str()));
        let reached: BTreeMap<_, _> = reached
            .map(|(path, t)| {
                let lasts = (effects.get(&t.applies.effect))
                    .and_then(|p| p.effect.as_ref())
                    .map(|e| e.base.duration)
                    .filter(|lasts| *lasts > 0.0);
                let applies = (t.applies.effect.as_str(), t.on_holder, lasts);
                (*path, (t.dealt_tag.as_str(), t.cooldown, applies))
            })
            .collect();
        eprintln!(
            "{class}: dealt triggers (tag, cooldown, (applies, on its holder, lasting)) its \
             dealers' hits reach {reached:?}; its minions' DoTs {ticks:?}"
        );
    }
    eprintln!("other uses whose minion's 0x4E is now read that run: {ready:?}");
}

/// The Solarion's step SO11, read from the install: its basic attack is the one 0x7E0, a 0xBA's
/// fields of fuel 15 spending 0 over the dump's four rows {spend, threshold, yaws}, so no listed
/// class's ready set changes. Printed: the multishots that now run.
#[test]
fn the_multishot_reads_its_rows_and_moves_only_the_printed_uses() {
    let (_, uses, _) = require_tables!();
    let shots: Vec<(&str, &tables::Multishot)> = (uses.iter())
        .filter_map(|held| match &held.kind {
            UseKind::Multishot(shot) => Some((held.path.as_str(), shot)),
            _ => None,
        })
        .collect();
    let basic = "abilities/solarion/basic_attack";
    assert!(shots.iter().map(|(path, _)| *path).eq([basic]), "{shots:?}");
    let shot = shots[0].1;
    let rows: Vec<(f32, f32, usize)> = (shot.rows.iter())
        .map(|row| (row.spend, row.threshold, row.yaws.len()))
        .collect();
    assert_eq!(
        rows,
        [
            (0.0, 0.0, 1),
            (1.0, 10.0, 3),
            (3.0, 17.0, 5),
            (5.0, 24.0, 7)
        ]
    );
    assert_eq!(
        shot.rows[3].yaws,
        [27.0, 18.0, 9.0, 0.0, -9.0, -18.0, -27.0]
    );
    let shooter = &shot.shooter;
    let read = (
        shooter.fuel_type,
        shooter.fuel_amount,
        shooter.speed,
        shot.unread,
    );
    assert_eq!(read, (15, 0.0, 40.0, false));
    let ready: Vec<&str> = (shots.iter().map(|(path, _)| *path))
        .filter(|path| uses.engine_ready(path))
        .collect();
    eprintln!("multishots that run: {ready:?}");
}

/// The Solarion's step SO12, read from the install: the toggles (0x10E f17) are the dinotamer's
/// two, whose off press waits 2 s (f18), the Solarion's two and the spirit tank's, so no class
/// listed before the Solarion holds one; the Solarion's two run, the spirit tank's since its
/// step RV2, and the Dino Tamer's since its step DT6 (listed since DT7).
#[test]
fn the_toggles_are_the_five_self_casts_and_all_five_run() {
    let (_, uses, _) = require_tables!();
    let toggles: Vec<(&str, f64)> = (uses.iter())
        .filter_map(|held| match &held.kind {
            UseKind::SelfCast(cast) if cast.toggle => Some((held.path.as_str(), cast.toggle_wait)),
            _ => None,
        })
        .collect();
    let want = [
        ("abilities/dinotamer/dinomount", 2.0),
        ("abilities/dinotamer/dinomount_dinotime", 2.0),
        ("abilities/solarion/prismatic_burst", 0.0),
        ("abilities/solarion/prismatic_burst_gem", 0.0),
        ("abilities/spirittank/active_spears", 0.0),
    ];
    assert_eq!(toggles, want);
    let ready: Vec<&str> = (toggles.iter().map(|(path, _)| *path))
        .filter(|path| uses.engine_ready(path))
        .collect();
    // The Revenant's Spears since its step RV2 (listed since RV7), its shaped hit's block part read;
    // the Dino Tamer's two mounts since its step DT6, their no-ride run.
    let want = [
        "abilities/dinotamer/dinomount",
        "abilities/dinotamer/dinomount_dinotime",
        "abilities/solarion/prismatic_burst",
        "abilities/solarion/prismatic_burst_gem",
        "abilities/spirittank/active_spears",
    ];
    assert_eq!(ready, want);
}

/// The Solarion's step SO13, read from the install: a damage over time a player's chain casts
/// now takes its s1.f8 mods and s1.f11 growth, and the Solarion's three, its minions' among them,
/// each give their holder ×0.975 PhysicalDamage and grow 2 % a refresh. Printed: each listed
/// class's damage over time a ready use reaches that now does, and each gem's, with its mods
/// {stat, op, amount} and growth.
#[test]
fn a_players_damage_over_time_takes_its_mods_and_the_solarions_three_lower_damage() {
    let (_, uses, effects) = require_tables!();
    let listed = [
        "icemage",
        "chloromancer",
        "adventurer",
        "neonninja",
        "gunslinger",
        "dracolyte",
        "knight",
        "tombraiser",
        "solarion",
    ];
    type Ruled = (Vec<(i64, i64, f32)>, f32);
    let mut classes: BTreeMap<&str, BTreeMap<&str, Ruled>> = BTreeMap::new();
    for held in uses.iter() {
        let class = held.path.split('/').nth(1).unwrap_or_default();
        if !listed.contains(&class) || !uses.engine_ready(&held.path) {
            continue;
        }
        let reach = effects.reach(held.reaches());
        let minions = (reach.prefabs.iter().chain(&reach.borne)).filter(|p| p.is_minion());
        let own: Vec<&Prefab> = minions
            .flat_map(|minion| effects.reach(minion.brain_abilities()).prefabs)
            .collect();
        for prefab in reach.prefabs.iter().chain(&own) {
            let Some(EffectDetail::Damage(damage)) = prefab.effect.as_ref().map(|e| &e.detail)
            else {
                continue;
            };
            if damage.modifiers.is_empty() && damage.growth == 0.0 {
                continue;
            }
            let mods = (damage.modifiers.iter()).map(|m| (m.stat, m.op, m.amount));
            let ruled = (mods.collect(), damage.growth);
            classes
                .entry(class)
                .or_default()
                .insert(&prefab.path, ruled);
        }
    }
    let solarion = classes.remove("solarion").unwrap_or_default();
    let want = [
        "abilities/solarion/familiar_phoenix_phlame",
        "abilities/solarion/guiding_light_searing_glare",
        "abilities/solarion/solar_flare_sun_burn",
    ];
    assert!(solarion.keys().eq(&want), "{solarion:?}");
    for (path, ruled) in &solarion {
        assert_eq!(ruled, &(vec![(0, 4, 0.975)], 0.02), "{path}");
    }
    eprintln!("listed classes' damage over time now taking mods or growth: {classes:?}");
    // A gem's, which any class may wear.
    let gems: BTreeMap<&str, Ruled> = (effects.iter())
        .filter(|prefab| prefab.path.starts_with("abilities/gems/"))
        .filter_map(|prefab| match prefab.effect.as_ref().map(|e| &e.detail) {
            Some(EffectDetail::Damage(damage))
                if !damage.modifiers.is_empty() || damage.growth != 0.0 =>
            {
                let mods = (damage.modifiers.iter()).map(|m| (m.stat, m.op, m.amount));
                Some((prefab.path.as_str(), (mods.collect(), damage.growth)))
            }
            _ => None,
        })
        .collect();
    eprintln!("gems' damage over time now taking mods or growth: {gems:?}");
}

/// Dungeon traps, read from the install: the four prefabs trap cells spawn (data/traps.yaml) run
/// whole with no item, so no trap stands silent.
#[test]
fn the_trap_blocks_prefabs_run_whole() {
    let (_, _, prefabs) = require_tables!();
    for name in [
        "trap_fireball_bullet",
        "trap_flamethrower",
        "trap_aimed_bomb_projectile",
        "trap_falling",
    ] {
        let readiness =
            tables::Readiness::of_chain(&format!("abilities/environment/{name}"), prefabs);
        assert!(readiness.chain_ready(), "{name}: {readiness:?}");
    }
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
    assert_eq!(throw.mask(), Some(1));
    let ready = tables::Readiness::of(&item, prefabs);
    assert!(ready.unread.is_empty(), "{ready:?}");
    assert!(ready.unknown().next().is_none() && ready.unknown_classes.is_empty());
    // Both of the class's bombs run, a stock of 1 and of 5.
    let stock = |name: &str| {
        let path = format!("abilities/adventurer/revamp/{name}");
        assert!(uses.engine_ready(&path), "{name}");
        match &uses.get(&path).expect("held").kind {
            UseKind::Thrower(throw) => (throw.charges, throw.mask()),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        (stock("bomb_bow"), stock("bomb_melee")),
        ((1, Some(1)), (5, Some(1)))
    );
    // The fuses on the mob side that an ability reaches are the Dracolyte's two idols alone, each
    // taking 1 a hit (the Dracolyte's step DR8); those none reaches are printed (the Fae
    // Trickster subclass's bombs and an event's, on 103-457).
    let reached: BTreeSet<&str> = (uses.iter())
        .flat_map(|held| prefabs.reach(held.reaches()).prefabs)
        .filter(|prefab| prefab.on_mob_side())
        .map(|prefab| prefab.path.as_str())
        .collect();
    let idols = [
        "abilities/dracolyte/idol_bomb2_effect_idol",
        "abilities/dracolyte/idol_bomb_effect_idol",
    ];
    assert_eq!(reached, BTreeSet::from(idols));
    let clamps = idols.map(|path| prefabs.get(path).and_then(|idol| idol.clamp));
    assert!(
        clamps
            .iter()
            .all(|clamp| clamp.is_some_and(|c| c.most == 1))
    );
    let unreached: Vec<&str> = (prefabs.iter())
        .filter(|prefab| prefab.on_mob_side() && !reached.contains(prefab.path.as_str()))
        .map(|prefab| prefab.path.as_str())
        .collect();
    eprintln!("fuses on the mob side no ability reaches: {unreached:?}");
}

/// The Boomeranger's two bullets are 0x22A by their data (Boomeranger step A4).
#[test]
fn the_boomerangs_are_returners_with_a_second_hit_and_a_turn_at_their_distance() {
    let (install, uses, _) = require_tables!();
    for name in ["boomerang_bow", "boomerang_melee"] {
        assert!(uses.engine_ready(&format!("abilities/adventurer/revamp/{name}")));
    }
    let bow = uses.get("abilities/adventurer/revamp/boomerang_bow");
    let Some(UseKind::Fan(fan)) = bow.map(|bow| &bow.kind) else {
        panic!("no fan: {bow:?}");
    };
    assert_eq!(
        (fan.yaws.as_slice(), fan.unread),
        ([5.0, 0.0, -5.0].as_slice(), false)
    );
    assert_eq!((fan.shooter.cooldown, fan.shooter.charges), (25.0, 4));
    let fans = uses.iter().filter_map(|use_| match &use_.kind {
        UseKind::Fan(fan) => Some((use_.path.as_str(), fan.yaws.len(), fan.unread)),
        _ => None,
    });
    let fans: Vec<_> = fans.collect();
    eprintln!("fans: {fans:?}");
    assert!(fans.iter().all(|(_, yaws, unread)| *yaws > 0 && !*unread));
    let flight = |name: &str| {
        let path = format!("abilities/adventurer/revamp/{name}");
        let data = install
            .read(&format!("prefabs/{path}.binfab"))
            .expect("held");
        Prefab::read(&path, &data)
            .and_then(|prefab| prefab.projectile)
            .expect("a projectile")
    };
    let bow = flight("boomerang_bullet_bow");
    let turn = bow.returner.as_ref().expect("a returner");
    assert_eq!((turn.distance, turn.turns, turn.mode), (15.0, 1, 2));
    assert_eq!((bow.hit.hit.factor, bow.hit.hit.flat), (6.5, 50));
    assert_eq!(
        (turn.back_hit.hit.factor, turn.back_hit.hit.flat),
        (6.5, 20)
    );
    let melee = flight("boomerang_bullet_melee");
    let turn = melee.returner.as_ref().expect("a returner");
    assert_eq!(turn.distance, 10.0);
    assert!(!melee.hit.hit.deals_damage() && !turn.back_hit.hit.deals_damage());
    assert!(melee.shape.is_none() && !melee.impact_at_end);
    // Its aura, a 0x108 inlined on 0x140, and the finder of a catch.
    let read = |name: &str| {
        let path = format!("abilities/adventurer/revamp/{name}");
        let data = install
            .read(&format!("prefabs/{path}.binfab"))
            .expect("held");
        Prefab::read(&path, &data).expect("a prefab")
    };
    let bullet = read("boomerang_bullet_melee");
    let details: Vec<&EffectDetail> = bullet.inline_details().collect();
    let [EffectDetail::Pulse(aura)] = details[..] else {
        panic!("no aura: {details:?}");
    };
    assert_eq!(
        aura.applies.effect,
        "abilities/adventurer/revamp/boomerang_damage_effect_melee"
    );
    assert_eq!(
        (aura.period, aura.shape, aura.offset, aura.delay),
        (
            0.25,
            Some(MeleeShape::Upright {
                radius: 1.75,
                length: 3.0
            }),
            [0.0; 3],
            0.0
        )
    );
    let finder = read("boomerang_effect_spawn_movementspeed_buff").finder;
    let finder = finder.expect("a finder");
    assert_eq!(finder.filters().collect::<Vec<_>>(), ["IsOwner"]);
    assert_eq!(finder.shape, Some(MeleeShape::Sphere { radius: 1.0 }));
}

/// `boomeranger_ability`, a bar item's alone, is the only tag of a bar item a gate asks for: the
/// bar's tags in a requirement's `Tags` reach this one cut and no other (Boomeranger step A3).
#[test]
fn the_bow_triples_cuts_read_their_fields_and_their_gates_tag_alone_sits_on_a_bar() {
    let (install, uses, _) = require_tables!();
    let read = |path: &str| {
        let data = install
            .read(&format!("prefabs/{path}.binfab"))
            .expect("held");
        Prefab::read(path, &data).expect("a prefab")
    };
    let reduction = read("abilities/adventurer/revamp/basic_attack_bow_reduction");
    let Some(EffectDetail::CooldownChange(cut)) = reduction.effect.map(|effect| effect.detail)
    else {
        panic!("not a cooldown change");
    };
    assert_eq!((cut.add, cut.multiply), (-1.15, 1.0));
    assert!(cut.covers(51) && cut.covers(3) && !cut.covers(23) && !cut.may_lengthen);
    let on_bars: BTreeSet<&str> = uses
        .iter()
        .flat_map(|ability| ability.tags.iter().map(String::as_str))
        .collect();
    let mut asked = BTreeSet::new();
    for entry in install.iter() {
        let Some(stem) = entry.path().strip_prefix("prefabs/") else {
            continue;
        };
        let Some(prefab) = stem
            .strip_suffix(".binfab")
            .and_then(|stem| Prefab::read(stem, &install.read_entry(entry).ok()?))
        else {
            continue;
        };
        for condition in prefab.requirements.iter().flat_map(|r| &r.conditions) {
            if let Condition::Tags(tags) = condition {
                let lower = tags.iter().map(|tag| tag.to_ascii_lowercase());
                asked.extend(lower.filter(|tag| on_bars.contains(tag.as_str())));
            }
        }
    }
    assert_eq!(
        asked.into_iter().collect::<Vec<_>>(),
        ["boomeranger_ability"]
    );
}

/// Boomeranger step A7, read from the install: the third swing's key throws one cyclone from a
/// ring, its pulses and cap as the prefabs write them.
#[test]
fn the_cyclone_reads_and_the_passive_no_longer_waits_on_it() {
    let (_, uses, prefabs) = require_tables!();
    let revamp = |name: &str| format!("abilities/adventurer/revamp/{name}");
    let summon = prefabs.get(&revamp("basic_melee_cyclone_summon")).unwrap();
    let EffectDetail::Spawn(spawn) = &summon.effect.as_ref().unwrap().detail else {
        panic!("basic_melee_cyclone_summon");
    };
    let ring = spawn.ring.unwrap();
    assert_eq!((ring.radius, ring.velocity), (1.0, [0.0, 4.0, 3.0]));
    assert_eq!(ring.offset, [0.0, 0.5, 0.0]);
    assert_eq!(spawn.prefabs, [revamp("basic_melee_cyclone_damage")]);
    let cyclone = prefabs.get(&revamp("basic_melee_cyclone_damage")).unwrap();
    let beam = cyclone.beam.as_ref().unwrap();
    assert_eq!((beam.period, beam.grow, beam.stays), (0.5, 0.5, true));
    assert!(beam.runs_all());
    let upright = MeleeShape::Upright {
        radius: 2.85,
        length: 6.5,
    };
    assert_eq!(beam.shape, Some(upright));
    let hit = beam.hit.hit;
    assert_eq!((hit.factor, hit.damage_type, hit.text), (2.5, 4, 0));
    assert_eq!(
        (cyclone.lifetime, cyclone.gravity),
        (Some(1.5), Some(-10.0))
    );
    let cap = cyclone.area_cap.as_ref().unwrap();
    assert_eq!((cap.count, cap.radius, cap.same_owner), (3, 30.0, true));
    assert!(uses.engine_ready(&revamp("passive_dummy")));
}

/// Boomeranger step A8b, read from the install: Final Fairy's trigger, its payload's hide and the
/// familiar on the bar; the passive and the familiar run whole; a minion's 0x216 runs (piratelord
/// step PC2), so First Mate's turret does not keep it from the engine.
#[test]
fn final_fairy_and_the_familiar_read_and_run_whole() {
    let (_, uses, prefabs) = require_tables!();
    let revamp = |name: &str| format!("abilities/adventurer/revamp/{name}");
    let detail = |name: &str| {
        &prefabs
            .get(&revamp(name))
            .unwrap()
            .effect
            .as_ref()
            .unwrap()
            .detail
    };
    let EffectDetail::Trigger(trigger) = detail("passive_effect_spawn_heal") else {
        panic!("passive_effect_spawn_heal");
    };
    assert!(trigger.on_saved && trigger.unread.is_empty());
    assert_eq!(trigger.cooldown, 200.0);
    let EffectDetail::SlotHide(hide) = detail("passive_effect_npc_hide") else {
        panic!("passive_effect_npc_hide");
    };
    assert_eq!((hide.slot, hide.reason, hide.hides), (28, 1, true));
    let spawner = prefabs
        .get(&revamp("passive_spawn_effect_spawner"))
        .unwrap();
    assert!(spawner.has(tables::HOLDER_HIDE_COMPONENT));
    let fairy = uses.get(&revamp("fairy_familiar")).unwrap();
    assert_eq!(fairy.slot_type, Some(28));
    assert_eq!(fairy.familiar, Some(revamp("fairy_familiar_npc")));
    assert!(uses.engine_ready(&fairy.path));
    assert!(uses.engine_ready("abilities/piratelord/cannon"));
}

/// Boomeranger step A6, read from the install: a bow hold's shots play the state's cycle, which
/// closes on the key its cuts wear; the third swing alone holds the key the cyclone wears, at
/// 0.5 s; and both weapons' slows read.
#[test]
fn the_boomerangers_keys_are_its_animations_and_its_weapons_slow() {
    let (install, uses, _) = require_tables!();
    let keys = tables::ShotKeys::load(install, uses);
    let path = "abilities/adventurer/revamp/basic_attack_bow";
    let turn: Vec<&str> = (0..6).filter_map(|shot| keys.key(path, shot)).collect();
    assert_eq!(
        turn,
        [
            "shoot",
            "shoot",
            "shoot",
            "shoot_right",
            "shoot_left",
            "shoot"
        ]
    );
    assert_eq!(
        keys.key("abilities/adventurer/revamp/boomerang_bow", 7),
        Some("shoot")
    );
    let read = |name: &str| {
        let path = format!("abilities/adventurer/revamp/{name}");
        let data = install
            .read(&format!("prefabs/{path}.binfab"))
            .expect("held");
        Prefab::read(&path, &data)
            .expect("a prefab")
            .effect
            .expect("an effect")
            .detail
    };
    let EffectDetail::Keys(worn) = read("basic_attack_combo_effect_bow") else {
        panic!("basic_attack_combo_effect_bow");
    };
    assert!(worn.iter().all(|on| on.key == "shoot_left") && worn.len() == 2);
    let EffectDetail::Keys(worn) = read("basic_melee_combo_effect") else {
        panic!("basic_melee_combo_effect");
    };
    assert_eq!(worn[0].key, "VFX_burst");
    let swings = tables::Swings::load(install).unwrap();
    let melee = swings.get("abilities/adventurer/revamp/basic_attack_melee");
    let bursts: Vec<(&str, f32)> = melee
        .iter()
        .flat_map(|swing| swing.events.iter().map(move |event| (swing, event)))
        .filter(|(_, (_, text))| text == "VFX_burst")
        .map(|(swing, (at, _))| (swing.variant.as_str(), *at))
        .collect();
    assert_eq!(bursts.len(), 1, "{bursts:?}");
    assert_eq!(bursts[0].0, "melee_swing_3");
    assert!((bursts[0].1 - 0.5).abs() < 0.01, "{bursts:?}");
    let slows = |use_: &tables::UseKind| match use_ {
        tables::UseKind::Shooter(shooter) => shooter.cast_modifiers.clone(),
        tables::UseKind::Melee(melee) => melee.cast_modifiers.clone(),
        other => panic!("{other:?}"),
    };
    for name in ["basic_attack_bow", "basic_attack_melee"] {
        let path = format!("abilities/adventurer/revamp/{name}");
        let slow = slows(&uses.get(&path).unwrap().kind);
        assert_eq!(
            slow.iter()
                .map(|m| (m.stat, m.op, m.amount))
                .collect::<Vec<_>>(),
            [(8, 4, 0.8)],
            "{name}"
        );
    }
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
            charge: None,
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
    let finds =
        |finder: &tables::Finder| (finder.filter.name().to_owned(), finder.count, finder.shape);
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
    let keys = tables::CreatureKeys::load(install, prefabs, &AbilityUses::default(), &[]);
    let times = keys.get(&bulb.path, "spin_begin").unwrap();
    let at: Vec<(f32, &str)> = (0..3).filter_map(|n| times.nth(n)).collect();
    assert!(
        at.iter()
            .zip([0.333, 0.667, 1.0])
            .all(|((a, key), b)| near(*a, b) && *key == "hit_begin"),
        "{at:?}"
    );
}

/// The bard's step BD3, its first step: its three swings, read as troved reads a listed class's
/// swapped swings, each play the three animations, whose hit falls with the `melee_0N` key of
/// Bardsong's basic window.
#[test]
fn the_bards_swings_carry_their_hits_and_their_melee_keys() {
    let (install, _, _) = require_tables!();
    let paths: Vec<String> = (1..=3)
        .map(|n| format!("abilities/bard/basic_attack_0{n}"))
        .collect();
    let swings =
        tables::Swings::default().with_more(install, "bard", paths.iter().map(String::as_str));
    assert!(swings.skipped.is_empty(), "{:?}", swings.skipped);
    for path in &paths {
        let swings = swings.get(path);
        assert_eq!(swings.len(), 3, "{path}");
        for (n, swing) in (1..).zip(swings) {
            let key = swing.event(&format!("melee_0{n}"));
            let hits: Vec<f32> = swing.hits().collect();
            eprintln!("{path} {}: hits {hits:?}, key {key:?}", swing.variant);
            assert!(key.is_some() && hits == [key.unwrap()], "{path} {n}");
        }
    }
}

/// Glitches step GL3, read from the install: the Lunar Lancer's transform is the one skin body
/// whose head parts draw at another scale than their own (FACT `FUN_14073e820`: a part at a head
/// point takes its body's head scale). Printed: the creature bodies' head-point parts whose own
/// scale is not 1, and by body the head-point parts drawn at another scale.
#[test]
fn the_lunar_lancers_transform_alone_draws_its_head_at_another_scale() {
    let (install, ..) = require_tables!();
    let head = |part: &&tables::SkinPart| {
        let point = &part.attach_point;
        (tables::HEAD_POINTS.iter()).any(|p| p.eq_ignore_ascii_case(point))
    };
    let (mut own_scale, mut redrawn) = (0, BTreeMap::<String, usize>::new());
    for entry in install.entries_in_dir(tables::SKIN_DIR) {
        let data = install.read_entry(entry).expect("read");
        let Some(skin) = tables::skin(&data) else {
            continue;
        };
        let first = (&skin.skeleton, &skin.parts, skin.head_scale);
        let creatures = (skin.creatures.iter()).map(|b| (&b.skeleton, &b.parts, b.head_scale));
        for (n, (skeleton, parts, scale)) in std::iter::once(first).chain(creatures).enumerate() {
            let heads = || parts.iter().filter(head);
            own_scale += heads().filter(|part| n > 0 && part.scale != 1.0).count();
            let scale = scale.unwrap_or(1.0);
            let off = heads().filter(|part| part.scale != scale).count();
            *redrawn.entry(skeleton.clone()).or_default() += off;
        }
    }
    redrawn.retain(|_, off| *off > 0);
    eprintln!("creature head-point parts of a scale not 1: {own_scale}");
    eprintln!("head-point parts drawn at their body's head scale, not their own: {redrawn:?}");
    let transform = "lunar_lancer_transform.skeleton.gr2";
    assert_eq!(redrawn.keys().collect::<Vec<_>>(), [transform]);
}

/// Piratelord step PC4, read from the install: every skin that dresses the Pirate Captain's decoy
/// skeleton, the level skins and the costumes, hangs a part at each attach point of both decoys'
/// 0x1B2, so troved finds each lost part's piece in the dressing of its birth. Printed: the skins
/// and their points.
#[test]
fn every_skin_dressing_the_pirate_decoys_hangs_a_piece_on_each_of_their_parts() {
    let (install, _, prefabs) = require_tables!();
    const SKELETON: &str = "pirate_decoy.skeleton.gr2";
    let decoys = [
        "abilities/piratelord/pirate_dummy_effect_decoy",
        "abilities/mods_02/piratelord/ability1_dummydefused_effect_decoy",
    ];
    let points: BTreeSet<String> = (decoys.iter())
        .flat_map(|decoy| &prefabs.get(decoy).expect("reached").parts)
        .map(|part| part.attach.to_ascii_lowercase())
        .collect();
    assert_eq!(points.len(), 16);
    let mut skins = 0;
    for entry in install.entries_in_dir(tables::SKIN_DIR) {
        let data = install.read_entry(entry).expect("read");
        let Some(skin) = tables::skin(&data) else {
            continue;
        };
        let Some(parts) = skin.creature_parts(SKELETON) else {
            continue;
        };
        let parts: Vec<&str> = parts
            .iter()
            .map(|part| part.attach_point.as_str())
            .collect();
        eprintln!("{}: {parts:?}", entry.name());
        let dressed: BTreeSet<String> = parts.iter().map(|p| p.to_ascii_lowercase()).collect();
        assert!(dressed.is_superset(&points), "{}", entry.name());
        skins += 1;
    }
    eprintln!("{skins} skins dress {SKELETON}");
    assert!(skins > 0);
}
