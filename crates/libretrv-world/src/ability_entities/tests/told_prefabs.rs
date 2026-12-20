//! What is told of held splitters and drains.

use super::*;

/// The prefabs of a server-only kind the captures show told, under `abilities/` (the 0x102
/// adds and spawns of the five captures of 103-455 to 103-457, 63 prefabs).
const TOLD_IN_GOLDENS: &str = "
    adventurer/revamp/boomerang_effect_stun_spawner chloromancer/big_effect_spawn_default
    dragon/gemopal_yeet_periodic equipment/enemydeath_heal equipment/enemydeath_movementspeed
    equipment/enemydeath_shield equipment/proc_balefire_soulthief_spawner
    equipment/proc_cooldown_reduction_5 equipment/proc_dragon_spawner
    gems/basic_attack_dot_spawner gems/battle_frenzy_spawner gems/battle_frenzy_spawner_large
    gems/flower_power_spawner gems/nova_dot gems/nova_dot_spawner gems/nova_snare_spawner
    gems/nova_stun gems/nova_stun_spawner gems/npcdeath_damage_aura_spawner
    gems/npcdeath_explosion_spawner gems/vampiric_spawner
    gunslinger/revamp/slowfall_dodge_removal_effects_spawner lunarlancer/revamp/basic_melee_energy
    lunarlancer/revamp/energy_remove_ondeath_spawner lunarlancer/revamp/gem_passive_spawner
    lunarlancer/revamp/gem_passive_spawner_transformed
    lunarlancer/revamp/lunar_leap_stat_buff_spawner
    lunarlancer/revamp/transform_fuel_remove_effect
    mods_01/adventurer/apply_cyclone_attack_combo_trigger
    mods_01/knight/apply_over_charge_effect_spawner mods_01/knight/over_charge_effect_spawner
    mods_01/neonninja/clone_jutsu_bomb_spawn mods_01/piratelord/apply_raiders_tag
    mods_01/shadowhunter/apply_tactical_shot_effect_spawner
    mods_01/shadowhunter/tactical_shot_effect_spawner neonninja/shadow_flip_effect_spawn
    neonninja/shadow_flip_effect_stealth_spawn
    progression/gathering/mount_block_harvester_effect_tier_chooser
    shadowhunter/revamp/dodge_buff_speed_splitter shadowhunter/revamp/dodge_combat_effects_spawner
    shadowhunter/revamp/passive_whisper_fuel_removel solarion/divine_radiance_trigger
    solarion/divine_radiance_trigger_phlame solarion/divine_radiance_trigger_sun_burn
    solarion/solar_wings_dodge_removal_effects_spawner
    subclass/adventurer/adventurer_effect_tier_chooser subclass/bard/battle_spawner
    subclass/bard/jubiliant_spawner subclass/bard/peaceful_spawner subclass/bard/periodic_spawner
    subclass/candy_barbarian/candy_barbarian_effect_tier_chooser
    subclass/dracolyte/dracolyte_effect_tier_chooser
    subclass/gun_slinger/gun_slinger_effect_tier_chooser
    subclass/ice_mage/ice_mage_effect_tier_chooser subclass/knight/knight_effect_defense_tier2
    subclass/knight/knight_effect_defense_tier9 subclass/knight/knight_effect_tier_chooser
    subclass/lunar_lancer/lunar_lancer_effect_tier_chooser
    subclass/neon_ninja/neon_ninja_effect_tier_chooser
    subclass/solarion/solarion_effect_tier_chooser
    subclass/tomb_raiser/tomb_raiser_effect_tier_chooser tombraiser/ghost_form_effect_spawn
    trickster/dodge_slowfall_listener
";

/// The install's told prefabs still show, and a draining minion is born as before.
#[test]
fn told_prefabs_still_show() {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let install = libretrv_content::Install::open(root).unwrap();
    let real = WorldContent::from_install(&install, "en").unwrap();
    let (uses, prefabs) = (&real.abilities, &real.prefabs);
    for name in TOLD_IN_GOLDENS.split_whitespace() {
        let found = prefabs.get(&format!("abilities/{name}")).expect(name);
        assert!(crate::effects::shows(found), "{name}");
    }
    // A fuel tier's stats child too.
    let held_lists = prefabs
        .iter()
        .filter_map(|prefab| match &prefab.effect.as_ref()?.detail {
            EffectDetail::Apply(list) if list.held => Some(list.effects.iter().collect()),
            EffectDetail::FuelTiers(tiers) => Some(tiers.tiers.iter().flat_map(|t| &t.1).collect()),
            _ => None,
        });
    let in_held: BTreeSet<&String> = held_lists.flat_map(|list: Vec<_>| list).collect();
    let moved = |found: &Prefab| -> Option<&str> {
        let kind = found.effect.as_ref()?.component;
        let silent = crate::effects::SERVER_ONLY.contains(&kind) || kind == PULSE_COMPONENT;
        let shape = crate::effects::TOLD_SHAPE
            .iter()
            .any(|kind| found.has(*kind));
        let shows = crate::effects::shows(found);
        match kind {
            libretrv_content::tables::DRAIN_COMPONENT => Some("drain"),
            0x110 if in_held.contains(&found.path) && !shows => Some("stats child"),
            _ if silent && shape && !shows => Some("transient tag alone"),
            _ => None,
        }
    };
    let brain_uses: BTreeSet<&str> = (prefabs.iter())
        .flat_map(|prefab| prefab.sequences.iter().flat_map(|s| &s.abilities))
        .map(String::as_str)
        .collect();
    let brain_ready = (brain_uses.into_iter()).filter(|path| {
        libretrv_content::tables::Readiness::of_brain_use(path, prefabs).chain_ready()
    });
    let ability_ready =
        (uses.iter().map(|held| held.path.as_str())).filter(|path| uses.engine_ready(path));
    let mut ready: BTreeMap<String, (&str, Vec<&str>)> = BTreeMap::new();
    for start in ability_ready.chain(brain_ready) {
        let reach = match uses.get(start) {
            Some(held) => prefabs.reach(held.reaches()).prefabs,
            None => prefabs.reach_mob([start]).prefabs,
        };
        for found in reach {
            if let Some(why) = moved(found) {
                let entry = ready.entry(found.path.clone()).or_insert((why, Vec::new()));
                entry.1.push(start);
            }
        }
    }
    eprintln!("ready prefabs whose told state moves (why, reached from): {ready:?}");
    // The gems' too (worn, `Registry::class_gems`): the kill aura's stats child, untold
    // as the captures show it (0 adds against its blast's 9, four Boomeranger probes).
    let gems = (real.items.under("")).filter(|item| item.gem.is_some());
    let gem_reach = gems.filter_map(|item| Some(prefabs.reach(uses.get(&item.path)?.reaches())));
    let gem_moves: BTreeSet<&str> = (gem_reach.flat_map(|reach| reach.prefabs))
        .filter(|found| moved(found).is_some())
        .map(|found| found.path.as_str())
        .collect();
    assert!(
        gem_moves
            .iter()
            .copied()
            .eq(["abilities/gems/npcdeath_damage_aura_stats"]),
        "{gem_moves:?}"
    );
    let every = prefabs.iter().filter(|found| moved(found).is_some());
    eprintln!(
        "prefabs whose told state moves, ready or not: {}",
        every.count()
    );
    // The Dracolyte idol minion's drain, never in its spawn. Shadow Flip's speed, whose mods alone
    // the official server shows. The unlisted Solarion's energy drain, Grave Goliath's absorb
    // splitter and drain, and the ghost form's drain and stats child. The rest of the Tomb
    // Raiser's splitters, branches and drains, never told. The Solarion's passive's intercepts and
    // drain, and Crystal Pop's drain. The Lunar Lancer's form's stats child and drain and its
    // clone's drain (unlisted). Force Flash's pulse of a transient tag alone (unlisted). The
    // Vanguardian's stance boost and the Solarion's five Prismatic Burst stats, and fuel tiers'
    // stats children. The Dino Tamer's two mounts' stats children, and the subclass passives'
    // stats children (the Bard's and the Knight's mount tiers). The all-class Pyrodisc gems' aura
    // stats, which trvd does not socket. The lucky allies' coin and pinzoin pulses of a transient
    // tag alone (unlisted), worn with their lists. As those, the delve banners' snare, energy and
    // random-shader pulses, worn while equipped.
    let idol = "abilities/dracolyte/idol_bomb2_effect_minion";
    let golem = "abilities/tombraiser/ultimate_minion_effect_minion";
    let (tomb, others): (Vec<String>, Vec<String>) =
        (ready.into_keys()).partition(|path| path.starts_with("abilities/tombraiser/"));
    let others_moving = [
        "abilities/bard/singing_crystal_effect_trigger".into(),
        "abilities/crimefighter/effect_boost_melee".into(),
        "abilities/crimefighter/super_buff_melee_spawn_effects".into(),
        "abilities/dinotamer/dinomount_effect_stats".into(),
        format!("{idol}_lifetime_short"),
        "abilities/equipment/banner_ondamage_snare".into(),
        "abilities/equipment/banner_ontakedamage_restoreenergy".into(),
        "abilities/equipment/proc_coin_aoe_splitter".into(),
        "abilities/equipment/proc_pinzoin_aoe_splitter".into(),
        "abilities/gems/increase_attack_speed".into(),
        "abilities/gems/npcdeath_damage_aura_stats".into(),
        "abilities/lunarlancer/revamp/madness_effect_stats".into(),
        "abilities/lunarlancer/revamp/madness_minion_effect_minion_lifetime".into(),
        "abilities/lunarlancer/revamp/transform_drain".into(),
        "abilities/neonninja/shadow_flip_effect_stats".into(),
        "abilities/solarion/familiar_rebirth_intercept".into(),
        "abilities/solarion/passive_start_empty_energy".into(),
        "abilities/solarion/prismatic_burst_effect_stats_01".into(),
        "abilities/solarion/prismatic_burst_effect_stats_02".into(),
        "abilities/solarion/prismatic_burst_effect_stats_03".into(),
        "abilities/solarion/prismatic_burst_effect_stats_04".into(),
        "abilities/solarion/prismatic_burst_effect_stats_05".into(),
        "abilities/solarion/prismatic_burst_energy_drain".into(),
        "abilities/solarion/solar_wings_intercept".into(),
    ];
    let bard = ["battle", "jubiliant"].map(|name| {
        (2..=9).map(move |tier| format!("abilities/subclass/bard/{name}_effect_tier_{tier}"))
    });
    let knight = (1..=7).map(|tier| format!("abilities/subclass/knight/knight_effect_tier{tier}"));
    let others_moving: Vec<String> = (others_moving.into_iter())
        .chain(bard.into_iter().flatten())
        .chain(knight)
        .chain(["effects/delve/track_npc_random_aoe".into()])
        .collect();
    assert!(others.iter().eq(others_moving.iter()), "{others:?}");
    let earlier = [
        "abilities/tombraiser/ghost_form_effect_energy_drain".to_owned(),
        "abilities/tombraiser/ghost_form_effect_stats".to_owned(),
        format!("{golem}_absorb_splitter"),
        format!("{golem}_healthdrain"),
    ];
    let later = [
        "heal_minion_effect_minion_healthdrain",
        "passive_soulbuff_splitter",
        "primary_frenzy_1",
        "primary_frenzy_2",
        "primary_frenzy_3",
        "primary_minionfuel_splitter_1",
        "primary_minionfuel_splitter_2",
        "primary_minionfuel_splitter_3",
        "primary_summon_1",
        "primary_summon_1_frenzy_1",
        "primary_summon_1_frenzy_2",
        "primary_summon_2",
        "primary_summon_2_frenzy_1",
        "primary_summon_3",
        "throw_minion_effect_minion_frenzy_splitter",
        "throw_minion_effect_minion_lifetime_short",
        "throw_minion_effect_minion_lifetime_short_frenzy",
    ];
    let later = later.map(|name| format!("abilities/tombraiser/{name}"));
    let mut want: Vec<String> = earlier.into_iter().chain(later).collect();
    want.sort();
    assert_eq!(tomb, want);
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 100.5, 0.5);
    let born = rig.spawn(
        EntitySpawn::new(idol, [100.5, GROUND + 1.0, 3.5], alice),
        10,
    );
    // A minion's spawn carries no effect (`MinionView`), and nothing is told of its drain.
    let id = sown(&born).first().expect("born").entity;
    let told = to(&born, 2);
    let told_effects = told.iter().filter(|event| {
        matches!(
            event,
            WorldEvent::EffectAdded { .. }
                | WorldEvent::EffectRefreshed { .. }
                | WorldEvent::EffectRemoved { .. }
        )
    });
    assert_eq!(told_effects.count(), 0, "{told:?}");
    let held: Vec<u64> = rig
        .view()
        .effects()
        .on(id)
        .map(|held| held.component)
        .collect();
    assert_eq!(held, [libretrv_content::tables::DRAIN_COMPONENT]);
}
