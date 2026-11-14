//! Chat end to end. Players' lines reach those who hear their channel, and come back to the
//! speaker: the say and world channels of its world, and the global channels of its language. The
//! `!` lines of an account in `admin.chat_accounts` are answered with system lines on its AS
//! connection; `!spawn` brings mobs into being, born from their prefabs as the mob catalog builds
//! them (the synthetic catalog: the counts of the observed births, no install), for every player
//! of its world, with their activation updates, and for those who enter later; `!despawn` takes
//! them away; the `!` lines of anyone else, or of everyone when the list is empty, are chat and
//! change nothing. Spawn templates are made up (tests/support), never captured bytes.

mod support;

use std::sync::Arc;
use std::time::Duration;

use trove_codec::Message;
use trove_codec::generated::exe_103_457 as wire;
use trove_entity::{Change, UpdateView, Val, wires};
use trove_world::data::{Data, Mob};
use troved::protocol;
use troved::world::content::{BIRTH_COMPONENTS, HUB_TAG, MobCatalog};

use support::*;

const EMAIL_A: &str = "admin.a@example.invalid";
const EMAIL_B: &str = "player.b@example.invalid";
const EMAIL_C: &str = "player.c@example.invalid";

const ADMIN: u64 = 900_000_000_000_501;
const WATCHER: u64 = 900_000_000_000_502;
const LATER: u64 = 900_000_000_000_503;

/// The admin's local account id: a fresh store gives the first account it allows id 1.
const ADMIN_ACCOUNT: i64 = 1;

/// The admin's commands, with the synthetic mob catalog.
async fn chat_harness() -> Harness {
    Harness::start_with(Options {
        chat_accounts: vec![ADMIN_ACCOUNT],
        mobs: Some(Arc::new(MobCatalog::synthetic())),
        ..Options::default()
    })
    .await
}

/// Sends `text` as a chat line on the AS and reads the system line that answers it.
async fn command(conn: &mut Client, text: &str) -> String {
    conn.send(&chat_line(text)).await;
    expect_system_line(conn).await
}

/// Where a mob placed `offset` from a player at `at` stands: the block centre at the player's
/// feet.
fn placed(at: [f32; 3], offset: [f32; 3]) -> [f32; 3] {
    [
        (at[0] + offset[0]).floor() + 0.5,
        at[1].round(),
        (at[2] + offset[2]).floor() + 0.5,
    ]
}

/// The data's mob named `name`.
fn mob_named(name: &str) -> &'static Mob {
    Data::builtin().named(name).unwrap()
}

/// A birth of `mob` read through trove-entity's reader: the eight components of the captured
/// births in their order, the position, the ability `slot` in slot 0 with the id after the
/// mob's, the home block under the mob, a yaw, the hub's tag and the mob's health, or the health
/// its own effects' mods in 0x0E f1 give it (docs/refactor.md step 4.2; Shadow Titans step B5);
/// after the eight, for a mob whose prefab is of another team than
/// the mobs', 0x0C with the mobs' team alone (docs/abilities-plan.md step 6a).
fn check_birth(birth: &Birth, mob: &Mob, slot: &str) {
    let view = UpdateView::parse(&birth.overrides).expect("the birth reads");
    let components: Vec<u64> = view.wires().collect();
    if let Some(team) = view.component(wires::TEAM) {
        assert_eq!(components, [&BIRTH_COMPONENTS[..], &[wires::TEAM]].concat());
        assert_eq!(
            (team.fields(0), team.field(1)),
            (vec![1], Some(Val::I64(protocol::MOB_TEAM)))
        );
    } else {
        assert_eq!(components, BIRTH_COMPONENTS);
    }
    let get = |wire, num| view.component(wire).and_then(|c| c.get(0, num));
    assert_eq!(
        get(wires::TRANSFORM, 0),
        Some(Val::Floats(birth.position.to_vec()))
    );
    let slots = view
        .component(wires::ABILITY_SLOTS)
        .and_then(|c| c.patch(0, 0))
        .expect("a delta of the slots");
    assert_eq!(slots.count, 16);
    // Slot 0 first; a mob of several abilities in its sequences has its others after it.
    let Some((0, Change::Update(Val::Obj(first)))) = slots.entries.first() else {
        panic!("slot 0 first: {:?}", slots.entries);
    };
    let ability = i64::try_from(birth.entity + 1).unwrap();
    let Some(Val::Prefab { path, id, .. }) = first.get(0, 0) else {
        panic!("an ability built from its prefab: {first:?}");
    };
    assert_eq!((path.as_str(), *id), (slot, ability));
    let home: Vec<i64> = birth.position.iter().map(|v| v.floor() as i64).collect();
    assert_eq!(get(wires::AI, 15), Some(Val::Ints(home)));
    assert!(matches!(get(wires::AI, 26), Some(Val::F32(_))));
    // A Titan is born as `!titan` bears it, its floor set's world tags after the hub's and a
    // boss's health (its own tests pin both).
    let floors = &trove_world::tower::TowerData::builtin().floors;
    let titan = floors.iter().any(|floor| floor.titan == mob.prefab);
    let hub = Val::Str(HUB_TAG.to_owned());
    let shown = |tags: &[Val]| tags.first() == Some(&hub) && (titan || tags.len() == 1);
    let tags = get(wires::TAGS, 1);
    let born = matches!(&tags, Some(Val::List(tags)) if shown(tags));
    assert!(born, "{tags:?}");
    let health = Some(Val::F64(f64::from(mob.health)));
    let stats = view.component(wires::STATS).and_then(|c| c.patch(0, 1));
    let own = stats.is_some_and(|mods| !mods.entries.is_empty());
    assert!(titan || own || get(wires::HEALTH, 22) == health);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admin_spawns_mobs_for_everyone_in_its_world() {
    let harness = chat_harness().await;
    assert_eq!(
        harness.allow_and_skip(ADMIN, "Admin").await,
        ADMIN_ACCOUNT as u64
    );
    harness.allow_and_skip(WATCHER, "Watcher").await;
    harness.allow_and_skip(LATER, "Later").await;

    // Logged in, not in a world yet.
    let mut lobby = as_login(&harness, ADMIN, EMAIL_A).await.ok().unwrap();
    assert_eq!(
        command(&mut lobby.conn, "!where").await,
        "You are not in a world."
    );
    assert_eq!(
        command(&mut lobby.conn, "!spawn fae").await,
        "You are not in a world."
    );
    drop(lobby);
    harness.wait_for_sessions(0).await;

    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    let mut watcher = enter(&harness, WATCHER, EMAIL_B, 2).await;
    let (_, admin_at, _) = expect_arrival(&mut watcher.world).await;
    expect_arrival(&mut admin.world).await;

    let help = command(&mut admin.as_conn, "!help").await;
    assert_eq!(
        help,
        "Commands: !help, !where, !spawn <name> [count 1-5], !despawn, \
         !titan <floor> [normal|hard|ultra] [health %], !floor <1-6>, \
         !dungeon [kit] [normal|hard|ultra], !arrival [list|drop <kit>], !pvp [on|off], \
         !protection [on|off], !probe <kind> <hi> <light>, !stamp <blueprint> [0|90|180|270], \
         !unstamp, !blueprints <prefix>, !pickup, !give <prefab> [count], \
         !drop <prefab> [count]. \
         !spawn takes fae, \
         spider, tortoise, tortoise_small, hoppet, howlug, trex, firefly, boss_highlands, \
         boss_peaceful, boss_undead, boss_fae, boss_frontier, boss_tundra, boss_candy, \
         boss_dragon, boss_radiant, boss_dino, boss_giantlands, mushroom, skeleton, ladybug, bee, \
         skeleton_knight, skeleton_noble, wildfae, wildfae_fighter, fae_spider, scarab, frostfae, \
         icebeetle, tundra_bee, candy_beetle, candy_bee, lava_skeleton, firebug, radiant_fae, \
         crystal_spider, trog, jade_beetle, viking_skeleton, shadow_drone, shadow_spider, \
         shadow_boot, shadow_crab, shadow_king_crab, shadowshroom_knight, shadowshroom_wizard, \
         shadowshroom_rogue, shadow_spectre, stingshot, shocksting, shadow_bat, shadow_knight, \
         shredclaw_shadow, shadowshroom_king, shadowshroom_queen, shadow_slugger, \
         shadow_skyscourge, dream_monster, spike_walker, weeping_prophet, pinata_god, \
         shadow_hydrakken, dreadnought, daughter_of_the_moon, spikebot, prophet_eye, \
         primordial_pinman, autumn_pinman, spring_pinman, summer_pinman, shadow_pinman, \
         winter_pinman, hydrasnek, moon_pistol, moon_disk, spring_pinata, summer_pinata, \
         autumn_pinata, winter_pinata, party_animal, crystal_pinata, romancing_pinata, \
         shamrockin_pinata, bobble_pod, bobble_pod_a, bobble_pod_b, bobble_pod_c, bobble_pod_d, \
         bobble_pod_e, bobble_pod_f, bobble_pod_g, bobble_pod_h."
    );
    let here = command(&mut admin.as_conn, "!where").await;
    let world = harness.server().worlds()[0].id;
    assert_eq!(
        here,
        format!(
            "You are in hub (world {world}) at {:.1}, {:.1}, {:.1}; 2 player(s) and 0 spawned \
             mob(s) here.",
            admin_at[0], admin_at[1], admin_at[2]
        )
    );

    // Two fae warriors beside the admin: both players see the births, then their activations.
    assert_eq!(
        command(&mut admin.as_conn, "!SPAWN Fae 2").await,
        "Spawned 2 fae near you, shown to 2 player(s) here."
    );
    let births = expect_births(&mut watcher.world, 2).await;
    for birth in &births {
        check_birth(birth, mob_named("fae"), &mob_named("fae").ability);
    }
    assert_eq!(expect_births(&mut admin.world, 2).await, births);
    let fae: Vec<(u64, String, [f32; 3])> = births
        .into_iter()
        .map(|birth| (birth.entity, birth.asset_path, birth.position))
        .collect();
    let entities: Vec<u64> = fae.iter().map(|(entity, _, _)| *entity).collect();
    assert_eq!(expect_activations(&mut watcher.world, 2).await, entities);
    assert_eq!(expect_activations(&mut admin.world, 2).await, entities);
    assert!(
        fae.iter()
            .all(|(_, path, _)| *path == mob_named("fae").prefab)
    );
    assert_eq!(fae[0].2, placed(admin_at, [3.0, 0.0, 0.0]));
    assert_eq!(fae[1].2, placed(admin_at, [3.0, 0.0, 2.0]));
    // Each mob's ability entity takes the id after the mob's, as the official server numbered.
    assert_eq!(entities[1], entities[0] + 2);
    assert!(entities[0] > admin.entity && entities[0] > watcher.entity);

    // A mob S1 never showed is born from its own prefab the same way.
    assert_eq!(
        command(&mut admin.as_conn, "!spawn tortoise").await,
        "Spawned 1 tortoise near you, shown to 2 player(s) here."
    );
    let born = expect_births(&mut watcher.world, 1).await;
    check_birth(
        &born[0],
        mob_named("tortoise"),
        &mob_named("tortoise").ability,
    );
    let tortoise: Vec<(u64, String, [f32; 3])> = born
        .into_iter()
        .map(|birth| (birth.entity, birth.asset_path, birth.position))
        .collect();
    assert_eq!(tortoise[0].1, "npc/tortoise_giant");
    assert_eq!(
        expect_activations(&mut watcher.world, 1).await,
        [tortoise[0].0]
    );
    expect_mobs(&mut admin.world, 1).await;
    expect_activations(&mut admin.world, 1).await;
    assert!(
        command(&mut admin.as_conn, "!where")
            .await
            .ends_with("2 player(s) and 3 spawned mob(s) here.")
    );

    // A player who enters later gets the players present, then each birth with its activation.
    let mut later = enter(&harness, LATER, EMAIL_C, 3).await;
    let present = [
        expect_arrival(&mut later.world).await.0,
        expect_arrival(&mut later.world).await.0,
    ];
    assert!(present.contains(&admin.entity) && present.contains(&watcher.entity));
    let mut replayed = Vec::new();
    for _ in 0..3 {
        let birth = expect_mobs(&mut later.world, 1).await.remove(0);
        assert_eq!(expect_activations(&mut later.world, 1).await, [birth.0]);
        replayed.push(birth);
    }
    assert_eq!(replayed[..2], fae[..]);
    assert_eq!(replayed[2], tortoise[0]);
    assert_eq!(expect_arrival(&mut admin.world).await.0, later.entity);
    assert_eq!(expect_arrival(&mut watcher.world).await.0, later.entity);

    // Unknown commands and bad arguments are answered and change nothing; a plain line gets no
    // answer.
    for (line, answer) in [
        ("!fly", "Unknown command; !help lists them."),
        (
            "!spawn fae 9",
            "Usage: !spawn <name> [count 1-5]; !help lists the names.",
        ),
        (
            "!spawn nobody",
            "Nothing is called nobody; !spawn takes fae, spider, tortoise, tortoise_small, \
             hoppet, howlug, trex, firefly, boss_highlands, boss_peaceful, boss_undead, \
             boss_fae, boss_frontier, boss_tundra, boss_candy, boss_dragon, boss_radiant, \
             boss_dino, boss_giantlands, mushroom, skeleton, ladybug, bee, skeleton_knight, \
             skeleton_noble, wildfae, wildfae_fighter, fae_spider, scarab, frostfae, icebeetle, \
             tundra_bee, candy_beetle, candy_bee, lava_skeleton, firebug, radiant_fae, \
             crystal_spider, trog, jade_beetle, viking_skeleton, shadow_drone, shadow_spider, \
             shadow_boot, shadow_crab, shadow_king_crab, shadowshroom_knight, \
             shadowshroom_wizard, shadowshroom_rogue, shadow_spectre, stingshot, shocksting, \
             shadow_bat, shadow_knight, shredclaw_shadow, shadowshroom_king, shadowshroom_queen, \
             shadow_slugger, shadow_skyscourge, dream_monster, spike_walker, weeping_prophet, \
             pinata_god, shadow_hydrakken, dreadnought, daughter_of_the_moon, spikebot, \
             prophet_eye, primordial_pinman, autumn_pinman, spring_pinman, summer_pinman, \
             shadow_pinman, winter_pinman, hydrasnek, moon_pistol, moon_disk, spring_pinata, \
             summer_pinata, autumn_pinata, winter_pinata, party_animal, crystal_pinata, \
             romancing_pinata, shamrockin_pinata, bobble_pod, bobble_pod_a, bobble_pod_b, \
             bobble_pod_c, bobble_pod_d, bobble_pod_e, bobble_pod_f, bobble_pod_g, bobble_pod_h.",
        ),
        ("!where now", "Usage: !where"),
        ("!give", "Usage: !give <prefab> [count]"),
        ("!give item/zq_potion 0", "Usage: !give <prefab> [count]"),
        // The placeholder content has no item catalog: no item is known.
        (
            "!give item/zq_potion 2",
            "The game has no item item/zq_potion.",
        ),
        ("!pvp maybe", "Usage: !pvp, !pvp on or !pvp off"),
        (
            "!protection half",
            "Usage: !protection, !protection on or !protection off",
        ),
    ] {
        assert_eq!(command(&mut admin.as_conn, line).await, answer, "{line}");
    }
    // A plain line is chat: the watcher hears it and the admin gets it back.
    admin.as_conn.send(&chat_line("hello")).await;
    assert_eq!(
        expect_player_line(&mut watcher.as_conn).await,
        said("Admin", "hello", HUB_SAY)
    );
    assert_eq!(
        expect_player_line(&mut admin.as_conn).await,
        said("Admin", "hello", HUB_SAY)
    );
    admin.as_conn.stays_open(Duration::from_millis(200)).await;
    watcher.world.stays_open(Duration::from_millis(10)).await;

    // !despawn: every player is told, and the next arrival gets none.
    assert_eq!(
        command(&mut admin.as_conn, "!despawn").await,
        "Removed 3 spawned mob(s)."
    );
    let all: Vec<u64> = replayed.iter().map(|(entity, _, _)| *entity).collect();
    for player in [&mut admin, &mut watcher, &mut later] {
        assert_eq!(expect_despawns(&mut player.world, 3).await, all);
    }
    assert_eq!(
        command(&mut admin.as_conn, "!despawn").await,
        "No spawned mobs here."
    );
    drop(later);
    for player in [&mut admin, &mut watcher] {
        expect_departure(&mut player.world).await;
    }
    harness.wait_for_players(2).await;
    let mut again = enter(&harness, LATER, EMAIL_C, 4).await;
    expect_arrival(&mut again.world).await;
    expect_arrival(&mut again.world).await;
    again.world.stays_open(Duration::from_millis(200)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawning_needs_the_installs_prefab_of_the_mob() {
    // Without a mob catalog, as on the placeholder content (R11 of docs/refactor.md), `!spawn`
    // says so and nothing reaches the world, spawn templates or not: they are loaded, not used.
    let bare = Harness::start_with(Options {
        chat_accounts: vec![ADMIN_ACCOUNT],
        spawn_templates: Some(spawn_templates(&[
            &mob_named("fae").prefab,
            &mob_named("spider").prefab,
        ])),
        ..Options::default()
    })
    .await;
    bare.allow_and_skip(ADMIN, "Admin").await;
    let mut admin = enter(&bare, ADMIN, EMAIL_A, 1).await;
    assert_eq!(
        command(&mut admin.as_conn, "!spawn spider").await,
        "No mobs can be spawned here: troved builds them from the game's files (world.content: \
         install), and this server runs without them."
    );
    admin.world.stays_open(Duration::from_millis(100)).await;

    // A catalog from an install without the mobs' prefabs: `!spawn` names the one it lacks.
    let none = trove_content::tables::Prefabs::default();
    let harness = Harness::start_with(Options {
        chat_accounts: vec![ADMIN_ACCOUNT],
        mobs: Some(Arc::new(MobCatalog::of(&none, Data::builtin()))),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(ADMIN, "Admin").await;
    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    assert_eq!(
        command(&mut admin.as_conn, "!spawn tortoise_small 2").await,
        "tortoise_small cannot be spawned: its prefab prefabs/npc/tortoise_small.binfab is not in \
         the install."
    );
    admin.world.stays_open(Duration::from_millis(100)).await;
    assert!(
        command(&mut admin.as_conn, "!where")
            .await
            .ends_with("1 player(s) and 0 spawned mob(s) here.")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anyone_elses_commands_change_nothing() {
    let harness = chat_harness().await;
    assert_eq!(
        harness.allow_and_skip(ADMIN, "Admin").await,
        ADMIN_ACCOUNT as u64
    );
    harness.allow_and_skip(WATCHER, "Watcher").await;
    harness.allow_and_skip(LATER, "Later").await;

    let mut player = enter(&harness, WATCHER, EMAIL_B, 2).await;
    let mut other = enter(&harness, LATER, EMAIL_C, 3).await;
    expect_arrival(&mut other.world).await;
    expect_arrival(&mut player.world).await;

    // The player is not in admin.chat_accounts: its `!` lines are chat like any other, heard by
    // the other player and echoed to it.
    let lines = [
        "!spawn fae 5",
        "!titan 1",
        "!help",
        "!where",
        "!despawn",
        "!fly",
    ];
    for line in lines {
        player.as_conn.send(&chat_line(line)).await;
    }
    for line in lines {
        assert_eq!(
            expect_player_line(&mut other.as_conn).await,
            said("Watcher", line, HUB_SAY)
        );
        assert_eq!(
            expect_player_line(&mut player.as_conn).await,
            said("Watcher", line, HUB_SAY)
        );
    }
    player.as_conn.stays_open(Duration::from_millis(300)).await;
    player.world.stays_open(Duration::from_millis(10)).await;
    other.world.stays_open(Duration::from_millis(10)).await;

    // Nothing was spawned: the admin entering now meets the two players and no mob, and its own
    // `!where` counts none.
    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    expect_arrival(&mut admin.world).await;
    expect_arrival(&mut admin.world).await;
    admin.world.stays_open(Duration::from_millis(200)).await;
    assert!(
        command(&mut admin.as_conn, "!where")
            .await
            .ends_with("3 player(s) and 0 spawned mob(s) here.")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chat_commands_are_off_by_default() {
    let harness = Harness::start_with(Options {
        mobs: Some(Arc::new(MobCatalog::synthetic())),
        ..Options::default()
    })
    .await;
    assert_eq!(
        harness.allow_and_skip(ADMIN, "Admin").await,
        ADMIN_ACCOUNT as u64
    );
    harness.allow_and_skip(WATCHER, "Watcher").await;
    let mut first = enter(&harness, ADMIN, EMAIL_A, 1).await;
    let mut watcher = enter(&harness, WATCHER, EMAIL_B, 2).await;
    expect_arrival(&mut watcher.world).await;
    expect_arrival(&mut first.world).await;
    let lines = ["!help", "!spawn fae", "!where"];
    for line in lines {
        first.as_conn.send(&chat_line(line)).await;
    }
    for line in lines {
        assert_eq!(
            expect_player_line(&mut watcher.as_conn).await,
            said("Admin", line, HUB_SAY)
        );
        assert_eq!(
            expect_player_line(&mut first.as_conn).await,
            said("Admin", line, HUB_SAY)
        );
    }
    first.as_conn.stays_open(Duration::from_millis(300)).await;
    first.world.stays_open(Duration::from_millis(10)).await;
    watcher.world.stays_open(Duration::from_millis(10)).await;
}

/// Joins the global chat channel `name` and reads the AS's confirmation.
async fn join_global(conn: &mut Client, name: &str) {
    conn.send(&global_join(name)).await;
    let confirmed = conn.expect(wire::NetNm::TYPE_ID).await;
    let Ok(wire::NetNmInner::ChannelJoin(join)) =
        wire::NetNm::from_raw(&confirmed).unwrap().inner()
    else {
        panic!("a channel join's confirmation");
    };
    assert_eq!(join.channel_name, name);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn players_hear_each_others_lines_by_channel() {
    let harness = Harness::start().await;
    harness.allow_and_skip(ADMIN, "Alpha").await;
    harness.allow_and_skip(WATCHER, "Beta").await;
    harness.allow_and_skip(LATER, "Gamma").await;
    let mut alpha = enter(&harness, ADMIN, EMAIL_A, 1).await;
    let mut beta = enter(&harness, WATCHER, EMAIL_B, 2).await;
    let mut gamma = enter(&harness, LATER, EMAIL_C, 3).await;
    for player in [&mut alpha, &mut beta, &mut gamma] {
        expect_arrival(&mut player.world).await;
        expect_arrival(&mut player.world).await;
    }
    // Each global channel's name differs, as one holding the player's name does; two share a
    // language.
    join_global(&mut alpha.as_conn, "Global_Alpha#en").await;
    join_global(&mut beta.as_conn, "Global_Beta#en").await;
    join_global(&mut gamma.as_conn, "Global_Gamma#de").await;

    // The say and world channels of the hub: everyone in it hears the line, and the speaker gets
    // it back.
    let world = "$Channel_World#-80001";
    for (text, channel) in [("near", HUB_SAY), ("far", world)] {
        alpha.as_conn.send(&chat_line_on(text, channel)).await;
        for listener in [&mut beta, &mut gamma, &mut alpha] {
            assert_eq!(
                expect_player_line(&mut listener.as_conn).await,
                said("Alpha", text, channel)
            );
        }
    }

    // A global channel: the players of its language hear it, each on the name it joined.
    alpha
        .as_conn
        .send(&chat_line_on("all", "Global_Alpha#en"))
        .await;
    assert_eq!(
        expect_player_line(&mut beta.as_conn).await,
        said("Alpha", "all", "Global_Beta#en")
    );
    assert_eq!(
        expect_player_line(&mut alpha.as_conn).await,
        said("Alpha", "all", "Global_Alpha#en")
    );
    gamma
        .as_conn
        .send(&chat_line_on("hallo", "Global_Gamma#de"))
        .await;
    assert_eq!(
        expect_player_line(&mut gamma.as_conn).await,
        said("Gamma", "hallo", "Global_Gamma#de")
    );

    // Not relayed, and not echoed: a global channel the speaker did not join, another world's
    // say channel, a channel troved does not know and an empty line.
    for (text, channel) in [
        ("theirs", "Global_Beta#en"),
        ("elsewhere", "$Channel_Say#-80002"),
        ("odd", "$Channel_Trade#-80001"),
        ("   ", HUB_SAY),
    ] {
        alpha.as_conn.send(&chat_line_on(text, channel)).await;
    }
    for listener in [&mut alpha, &mut beta, &mut gamma] {
        listener
            .as_conn
            .stays_open(Duration::from_millis(300))
            .await;
        listener.world.stays_open(Duration::from_millis(10)).await;
    }
}

/// The admin's commands with the content and mob catalog of the install `TROVE_INSTALL` names;
/// `None`, said, without one.
async fn install_harness() -> Option<(Harness, Arc<MobCatalog>)> {
    install_harness_in(None).await
}

/// [`install_harness`] serving the hub entry `entry`, else the synthetic one.
async fn install_harness_in(
    entry: Option<Arc<troved::HubEntry>>,
) -> Option<(Harness, Arc<MobCatalog>)> {
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return None;
    };
    let root = std::path::PathBuf::from(root);
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return None;
    }
    let content = troved::world::tables::from_install(&root).expect("the install's content loads");
    let mobs = Arc::new(MobCatalog::of(&content.prefabs, &content.data));
    for (mob, refusal) in mobs.refused() {
        eprintln!("{}: {refusal}", mob.name);
    }
    let harness = Harness::start_with(Options {
        chat_accounts: vec![ADMIN_ACCOUNT],
        mobs: Some(Arc::clone(&mobs)),
        world_content: Some(content),
        content: entry,
        ..Options::default()
    })
    .await;
    Some((harness, mobs))
}

/// The ability path of each slot a birth's 0x16 delta writes, by slot.
fn slot_paths(birth: &Birth) -> Vec<(u64, String)> {
    let view = UpdateView::parse(&birth.overrides).expect("the birth reads");
    let slots = view
        .component(wires::ABILITY_SLOTS)
        .and_then(|c| c.patch(0, 0));
    let entries = slots.expect("a delta of the slots").entries;
    let path = |change: &Change| match change {
        Change::Update(Val::Obj(slot)) => match slot.get(0, 0) {
            Some(Val::Prefab { path, .. }) => path.clone(),
            other => panic!("an ability built from its prefab: {other:?}"),
        },
        other => panic!("a slot: {other:?}"),
    };
    entries
        .iter()
        .map(|(at, change)| (*at, path(change)))
        .collect()
}

/// Install-gated (`TROVE_INSTALL`), names and counts only: `!titan 1 hard` brings the Spike
/// Walker beside the admin as a boss of floor 1's Hard level, which its birth tells (0x56 f10;
/// Shadow Tower step T7B), its brain's seven abilities in its slots in the order they first
/// appear, its floor set's world tag among its tags, its own name (no 0x56 f4), and its Hard
/// numbers in 0x0E f0 and 0x02 f22 (Shadow Titans step B1, OBSERVED 103-463 capture 2026-11-14):
/// PhysicalDamage and SpellDamage 12, MaxHealth 209,925,000 (as an f32), Stability 21,621.88,
/// MovementSpeed 68 and stat 12 907.5; a roster boss's slot 0 holds its first sequence's ability
/// (Shadow Titans step W1).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admin_brings_a_floors_titan_with_its_slots_tags_and_level() {
    let Some((harness, _)) = install_harness().await else {
        return;
    };
    harness.allow_and_skip(ADMIN, "Admin").await;
    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    // A roster boss whose first sequence is not the basic attack: that sequence's slam in slot 0.
    command(&mut admin.as_conn, "!spawn boss_radiant").await;
    let radiant = expect_births(&mut admin.world, 1).await.remove(0);
    assert_eq!(
        slot_paths(&radiant)[0],
        (0, "abilities/npc/slam".to_owned())
    );
    expect_activations(&mut admin.world, 1).await;
    assert_eq!(
        command(&mut admin.as_conn, "!titan 1 hard").await,
        "Spawned floor 1's hard Titan near you, shown to 1 player(s) here."
    );
    let titan = expect_births(&mut admin.world, 1).await.remove(0);
    assert_eq!(titan.asset_path, "npc/shadowtitan/spikewalker");
    assert_eq!(
        expect_activations(&mut admin.world, 1).await,
        [titan.entity]
    );
    let abilities = [
        "spikestamp",
        "melee_left",
        "melee_right",
        "spawn_spikebots",
        "porcupine",
        "porcupine_noendanim",
        "porcupine_charge",
    ];
    let expected: Vec<(u64, String)> = (0..)
        .zip(abilities)
        .map(|(slot, name)| {
            (
                slot,
                format!("abilities/npc/shadowtitan/spikewalker_{name}"),
            )
        })
        .collect();
    assert_eq!(slot_paths(&titan), expected);
    let view = UpdateView::parse(&titan.overrides).unwrap();
    let get = |wire, num| view.component(wire).and_then(|c| c.get(0, num));
    let Some(Val::List(tags)) = get(wires::TAGS, 1) else {
        panic!("its added tags");
    };
    assert!(
        tags.contains(&Val::Str("shadowTower6".to_owned())),
        "{tags:?}"
    );
    assert_eq!(get(wires::AI, 4), None, "the prefab's name stands");
    assert_eq!(get(wires::AI, 10), Some(Val::Int(9)), "its level");
    assert_eq!(get(wires::HEALTH, 22), Some(Val::F64(209_925_000.0)));
    let stats = view
        .component(wires::STATS)
        .and_then(|c| c.patch(0, 0))
        .unwrap();
    let told =
        |at| (stats.entries.iter()).find_map(|(stat, change)| (*stat == at).then_some(change));
    let hard = [
        (0, 12.0),
        (1, 12.0),
        (2, 209_925_000.0),
        (6, 21_621.88),
        (8, 68.0),
        (12, 907.5),
    ];
    for (stat, value) in hard {
        assert_eq!(
            told(stat),
            Some(&Change::Update(Val::F32(value))),
            "stat {stat}"
        );
    }
}

/// The ids of the next update of the entity `service` (another message comes first only when
/// `skip`): its 0x2CE f0, the world health bar's list.
async fn health_bar_list(conn: &mut Client, service: u64, skip: bool) -> Vec<i64> {
    loop {
        let message = conn.next().await;
        let to = message.field(0).and_then(|field| field.value.as_int());
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID || to != Some(service.into()) {
            assert!(skip, "0x{:08X} before the list", message.type_id);
            continue;
        }
        let run = message.field(1).and_then(|f| f.value.as_bytes()).unwrap();
        let view = UpdateView::parse(run).unwrap();
        let Some(Val::List(ids)) = view.component(0x2CE).and_then(|c| c.get(0, 0)) else {
            panic!("the whole list");
        };
        let id = |id: &Val| match id {
            Val::I64(id) => *id,
            other => panic!("{other:?}"),
        };
        return ids.iter().map(id).collect();
    }
}

/// Install-gated (`TROVE_INSTALL`), ids only, in a made-up hub entry whose service entity holds
/// 0x2CE: a Titan's birth sends that entity its id in 0x2CE f0, a player who enters later gets
/// the list, its removal takes the id out, and a roster boss adds nothing (Shadow Titans step W4).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_titan_is_on_the_world_health_list_from_its_birth_to_its_removal() {
    const SERVICE: u64 = 3;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    let body = trove_entity::EntityBuilder::new(0x36, SERVICE.cast_signed())
        .push_default(0x2CE)
        .unwrap()
        .assemble();
    let service = trove_codec::RawMessage {
        type_id: wire::WorldServiceState::TYPE_ID,
        fields: vec![
            trove_codec::RawField::uint(0, SERVICE),
            trove_codec::RawField::bytes(1, body),
            trove_codec::RawField::text(2, "worldhealthservice"),
        ],
    };
    support::columns::write_shared_entry_services(&path, &[(48, 48)], 40, &[service]);
    let entry = Some(support::entry::built(&path));
    let Some((harness, _)) = install_harness_in(entry).await else {
        return;
    };
    harness.allow_and_skip(ADMIN, "Admin").await;
    harness.allow_and_skip(LATER, "Later").await;
    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    // The entry's service after the own entity; then a roster boss, which adds nothing.
    admin.world.expect(wire::WorldServiceState::TYPE_ID).await;
    command(&mut admin.as_conn, "!spawn boss_radiant").await;
    expect_births(&mut admin.world, 1).await;
    expect_activations(&mut admin.world, 1).await;
    command(&mut admin.as_conn, "!titan 1").await;
    let titan = expect_births(&mut admin.world, 1).await.remove(0).entity;
    let titan = i64::try_from(titan).unwrap();
    assert_eq!(
        health_bar_list(&mut admin.world, SERVICE, false).await,
        [titan]
    );
    let mut later = enter(&harness, LATER, EMAIL_C, 2).await;
    assert_eq!(
        health_bar_list(&mut later.world, SERVICE, true).await,
        [titan]
    );
    command(&mut admin.as_conn, "!despawn").await;
    for conn in [&mut admin.world, &mut later.world] {
        assert!(
            health_bar_list(conn, SERVICE, true).await.is_empty(),
            "gone"
        );
    }
}

/// Install-gated (`TROVE_INSTALL`), shares of a Titan's health only (Shadow Titans steps S3a, B1
/// and B5): a Titan's own 0x140 goes on it at its birth, its mods in its spawn's 0x0E f1 and the
/// health they give in its 0x02, with nothing told after (OBSERVED 103-463 capture 2026-11-14, 3
/// of 3 Dreadnoughts). `!titan 5` brings a Dreadnought of 3 × its numbers' MaxHealth, past the
/// client's bound of 10⁹; `!titan 4 ultra` a Hydrakken of 3 ×, its buff asking for the Ultra floor
/// set's tag; `!titan 4 hard` one left at its numbers'.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_titans_own_buff_at_its_birth_triples_its_health_where_its_tags_allow() {
    let Some((harness, _)) = install_harness().await else {
        return;
    };
    harness.allow_and_skip(ADMIN, "Admin").await;
    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    for (line, times, mods) in [
        ("!titan 5", 3.0, 1),
        ("!titan 4 ultra", 3.0, 1),
        ("!titan 4 hard", 1.0, 0),
    ] {
        command(&mut admin.as_conn, line).await;
        let birth = expect_births(&mut admin.world, 1).await.remove(0);
        let view = UpdateView::parse(&birth.overrides).unwrap();
        let Some(Val::F64(health)) = view.component(wires::HEALTH).and_then(|c| c.get(0, 22))
        else {
            panic!("its health at birth");
        };
        let stats = view.component(wires::STATS).unwrap();
        let most = stats
            .patch(0, 0)
            .unwrap()
            .entries
            .into_iter()
            .find_map(|entry| match entry {
                (2, Change::Update(Val::F32(most))) => Some(f64::from(most)),
                _ => None,
            });
        let own = stats.patch(0, 1).map_or(0, |mods| mods.entries.len());
        let share = health / most.expect("its MaxHealth");
        assert!(
            (share - times).abs() < 1e-6 && own == mods,
            "{line}: {share} {own}"
        );
        // No health told up to its activation, read past the client's filter of mob updates.
        loop {
            let Some(Read::Message(message)) = admin.world.read(TIMEOUT).await else {
                panic!("no activation");
            };
            if troved::reading::parse_object_activation(&message).is_some() {
                break;
            }
            assert!(
                troved::reading::parse_health_update(&message).is_none(),
                "{line}"
            );
        }
        command(&mut admin.as_conn, "!despawn").await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        admin.world.drain().await;
    }
}

/// The install's prefabs, once: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test
/// chat the_installs_mobs_are_born_well_formed -- --nocapture`. Every `!spawn` name is born from
/// its prefab and its messages checked for form; only counts and sizes are printed. Without the
/// variable it does nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_installs_mobs_are_born_well_formed() {
    let Some((harness, mobs)) = install_harness().await else {
        return;
    };
    harness.allow_and_skip(ADMIN, "Admin").await;
    harness.allow_and_skip(WATCHER, "Watcher").await;
    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    let mut watcher = enter(&harness, WATCHER, EMAIL_B, 2).await;
    expect_arrival(&mut watcher.world).await;
    expect_arrival(&mut admin.world).await;
    let mut spawned = 0;
    for (id, mob) in Data::builtin().roster() {
        let reply = command(&mut admin.as_conn, &format!("!spawn {} 2", mob.name)).await;
        if !reply.starts_with("Spawned") {
            eprintln!("{}: {reply}", mob.name);
            continue;
        }
        // Both players get the births, then their activations; what the mobs do meanwhile
        // (they wander) is skipped. A Titan that never walks comes alone (Shadow Titans HK1): the
        // reply's `Spawned <n>`.
        let n: usize = reply["Spawned ".len()..][..1].parse().unwrap();
        let births = expect_births(&mut watcher.world, n).await;
        for birth in &births {
            assert_eq!(birth.asset_path, mob.prefab);
            let slot = mobs.slot_ability(id, 0);
            check_birth(birth, mob, slot.as_deref().unwrap_or(&mob.ability));
        }
        let entities: Vec<u64> = births.iter().map(|birth| birth.entity).collect();
        assert_eq!(expect_activations(&mut watcher.world, n).await, entities);
        assert_eq!(expect_births(&mut admin.world, n).await, births);
        assert_eq!(expect_activations(&mut admin.world, n).await, entities);
        let sizes: Vec<usize> = births.iter().map(|birth| birth.overrides.len()).collect();
        eprintln!(
            "{}: births of {sizes:?} override bytes, each activated",
            mob.name
        );
        spawned += 1;
        // Gone again before the next kind: the world keeps at most 64 mobs, and a shooter's
        // bullets would come between the next births.
        command(&mut admin.as_conn, "!despawn").await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        watcher.world.drain().await;
        admin.world.drain().await;
    }
    assert_eq!(
        spawned,
        Data::builtin().roster().count(),
        "every mob is born"
    );
    let removed = command(&mut admin.as_conn, "!despawn").await;
    eprintln!("{removed}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admin_switches_pvp_for_its_world() {
    let harness = chat_harness().await;
    harness.allow_and_skip(ADMIN, "Admin").await;
    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    assert_eq!(
        command(&mut admin.as_conn, "!pvp").await,
        "PvP is off in hub."
    );
    assert_eq!(
        command(&mut admin.as_conn, "!pvp on").await,
        "PvP is on in hub."
    );
    assert_eq!(
        command(&mut admin.as_conn, "!PVP").await,
        "PvP is on in hub."
    );
    assert_eq!(
        command(&mut admin.as_conn, "!pvp OFF").await,
        "PvP is off in hub."
    );
    // Each switch is stored and audited as the server, naming the admin's account.
    let rows: Vec<trove_admin::results::AuditEntry> = harness
        .admin()
        .await
        .call_as(&trove_admin::Request::AuditTail(
            trove_admin::AuditTailParams {
                n: 10,
                action_prefix: Some("world.pvp".to_owned()),
            },
        ))
        .await
        .unwrap();
    let notes: Vec<_> = rows.iter().map(|row| row.note.as_deref()).collect();
    assert_eq!(
        notes,
        [
            Some("pvp on; asked in chat by account:1"),
            Some("pvp off; asked in chat by account:1")
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admin_switches_the_protection_of_its_world() {
    use trove_codec::generated::exe_103_457 as wire;

    // A shared hub entry of four synthetic ground columns, each owned by 1 (field 4).
    let dir = tempfile::tempdir().unwrap();
    let entry = dir.path().join("entry.jsonl");
    let origins = [(48, 48), (64, 48), (48, 64), (64, 64)];
    support::columns::write_shared_entry(&entry, &origins, 40);
    let harness = Harness::start_with(Options {
        chat_accounts: vec![ADMIN_ACCOUNT],
        content: Some(support::entry::built(&entry)),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(ADMIN, "Admin").await;
    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    // The entry's other three columns, as captured (`enter` read the first).
    let owner = |message: &trove_codec::RawMessage| {
        (
            message.field(4).and_then(|f| f.value.as_int()),
            message.field(5).and_then(|f| f.value.as_int()),
        )
    };
    for _ in 0..3 {
        let column = admin.mapdata.expect(wire::WorldMapData::TYPE_ID).await;
        assert_eq!(owner(&column), (Some(1), None));
    }
    assert_eq!(
        command(&mut admin.as_conn, "!protection").await,
        "Protection is on in hub: the official protection holds."
    );
    assert_eq!(
        command(&mut admin.as_conn, "!protection off").await,
        "Protection is off in hub: every block can be mined."
    );
    // The admin's client gets the entry's columns again, opened: no owner, and field 5 set,
    // which releases a column the client holds.
    let mut again = Vec::new();
    for _ in 0..origins.len() {
        let column = admin.mapdata.expect(wire::WorldMapData::TYPE_ID).await;
        assert_eq!(owner(&column), (None, Some(1)));
        let data = wire::WorldMapData::from_raw(&column).unwrap();
        again.push((data.x.unwrap_or(0), data.z.unwrap_or(0)));
    }
    again.sort_unstable();
    assert_eq!(again, [(48, 48), (48, 64), (64, 48), (64, 64)]);
    assert_eq!(
        command(&mut admin.as_conn, "!PROTECTION").await,
        "Protection is off in hub: every block can be mined."
    );
    assert_eq!(
        command(&mut admin.as_conn, "!protection On").await,
        "Protection is on in hub: the official protection holds."
    );
    for _ in 0..origins.len() {
        let column = admin.mapdata.expect(wire::WorldMapData::TYPE_ID).await;
        assert_eq!(owner(&column), (Some(1), None), "as captured again");
    }
    // Each switch is stored and audited as the server, naming the admin's account.
    let mut client = harness.admin().await;
    let rows: Vec<trove_admin::results::AuditEntry> = client
        .call_as(&trove_admin::Request::AuditTail(
            trove_admin::AuditTailParams {
                n: 10,
                action_prefix: Some("world.protection".to_owned()),
            },
        ))
        .await
        .unwrap();
    let notes: Vec<_> = rows.iter().map(|row| row.note.as_deref()).collect();
    assert_eq!(
        notes,
        [
            Some("protection off; asked in chat by account:1"),
            Some("protection on; asked in chat by account:1")
        ]
    );
    let worlds: Vec<trove_admin::results::WorldSummary> = client
        .call_as(&trove_admin::Request::WorldList)
        .await
        .unwrap();
    assert!(worlds.iter().all(|world| world.protection));
}

/// The active class's experience in the class progression 0x14 of an update of the own entity:
/// field 1 at the index field 2 names.
fn class_xp(message: &trove_codec::RawMessage) -> Option<i64> {
    let run = message.field(1)?.value.as_bytes()?.to_vec();
    let view = UpdateView::parse(&run).ok()?;
    let class = view.component(wires::CLASS)?;
    let Val::Int(active) = class.get(0, 2)? else {
        return None;
    };
    match class.get(0, 1)? {
        Val::List(values) => match values.get(usize::try_from(active).ok()?)? {
            Val::Int(xp) => Some(*xp),
            _ => None,
        },
        _ => None,
    }
}

/// Uses class abilities beside a spawned fae until it dies; the experience the kill granted and
/// the own update that followed it.
async fn kill_a_fae(
    admin: &mut Player,
) -> (
    Vec<troved::world::net_event::Param>,
    trove_codec::RawMessage,
) {
    use trove_codec::Blob;
    use troved::world::net_event::{self, Param};

    // The client has loaded the world (its first MovementUpdate): the fae may fight it, and
    // so stays beside it.
    admin
        .world
        .send(&movement_update(admin.entity, [63.5, 85.0, 64.5], 1.0))
        .await;
    expect_confirm(&mut admin.world, admin.entity).await;
    assert!(
        command(&mut admin.as_conn, "!spawn fae")
            .await
            .starts_with("Spawned 1 fae near you")
    );
    for counter in 1..=12 {
        admin
            .world
            .send(
                &wire::WorldNetEvent {
                    entity_id: admin.entity,
                    params: Blob::new(
                        "NetEventParams",
                        net_event::encode_params(&[
                            Param::Int64(9001),
                            Param::Int64(counter),
                            Param::Text(b"abilities/knight/shieldbash".to_vec().into()),
                        ]),
                    ),
                    event_name: net_event::BEGIN_OR_QUEUE_INTERACTION.to_owned(),
                    ..Default::default()
                }
                .to_raw(),
            )
            .await;
        // Up to the strike's frame: the kill's GrantExperience, or the next hit.
        loop {
            let message = admin.world.next().await;
            if message.type_id != wire::WorldNetEvent::TYPE_ID {
                continue;
            }
            let (_, name, params) = server_event(&message);
            if name == "GrantExperience" {
                let update = admin.world.expect(wire::WorldEntityUpdate::TYPE_ID).await;
                return (params, update);
            }
            if name == "OnDamageDealt" {
                break;
            }
        }
    }
    panic!("the fae still lives after twelve abilities");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kill_grants_experience_that_the_next_entry_keeps() {
    use troved::world::net_event::Param;

    let harness = chat_harness().await;
    assert_eq!(
        harness.allow_and_skip(ADMIN, "Admin").await,
        ADMIN_ACCOUNT as u64
    );
    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    let (granted, update) = kill_a_fae(&mut admin).await;
    assert_eq!(granted, [Param::Int(6)]);
    assert_eq!(class_xp(&update), Some(6));
    drop(admin);
    harness.wait_for_sessions(0).await;

    // Back in, the class kept its experience: the next kill takes it to 12.
    let mut again = enter(&harness, ADMIN, EMAIL_A, 2).await;
    let (_, update) = kill_a_fae(&mut again).await;
    assert_eq!(class_xp(&update), Some(12));
}

/// `!drop` and the pick-up (docs/gear-plan.md step 13): a made-up sword drops as a cube that
/// waits; the admin's `Loot (cube)` makes it fly to the admin, the bag gets the sword and the
/// "+n" notice follows; a potion's cube collects itself at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_sword_waits_for_its_loot_and_a_potion_collects_itself() {
    use trove_content::tables::{Gear, ItemCatalog, ItemDef};
    use trove_world::WorldContent;

    const SWORD: &str = "equipment/zq_sword";
    const POTION: &str = "item/zq_potion";
    let items = ItemCatalog::from_items(vec![
        ItemDef {
            category: "Equipment".into(),
            name_key: "$zq_sword_name".into(),
            gear: Some(Gear {
                level_requirement: 0,
                upgrades: 0,
                level: 0,
                rolls: Vec::new(),
                effects: String::new(),
            }),
            ..ItemDef::new(SWORD)
        },
        ItemDef {
            category: "Items".into(),
            stackable: true,
            name_key: "$zq_potion_name".into(),
            ..ItemDef::new(POTION)
        },
    ]);
    let content: Arc<WorldContent> =
        Arc::new(Arc::unwrap_or_clone(troved::world::tables::placeholder()).with_items(items));
    let harness = Harness::start_with(Options {
        chat_accounts: vec![ADMIN_ACCOUNT],
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(ADMIN, "Admin").await;
    let mut admin = enter(&harness, ADMIN, EMAIL_A, 1).await;
    let own = admin.entity;

    // The cube of a loot spawn: its entity and its own section's field 7 (collects itself).
    let cube_spawn = |message: &trove_codec::RawMessage| -> Option<(u64, bool)> {
        (message.type_id == wire::WorldSpawnEntity::TYPE_ID).then_some(())?;
        let blob = message.field(1)?.value.as_bytes()?;
        (blob.first() == Some(&protocol::LOOT_KIND_BYTE)).then_some(())?;
        let entity = trove_content::binfab::parse_entity(blob).ok()?;
        let section = trove_content::binfab::parse_sections(entity.component(0x00)?);
        let collects =
            section.sections.get(1)?.get(7) == Some(&trove_content::binfab::Value::Varint(2));
        Some((u64::try_from(entity.id).ok()?, collects))
    };

    assert_eq!(
        command(&mut admin.as_conn, &format!("!drop {SWORD}")).await,
        format!("Dropped 1 of {SWORD}; loot it to pick it up.")
    );
    let (cube, collects) = loop {
        let message = admin.world.next().await;
        if let Some(found) = cube_spawn(&message) {
            break found;
        }
    };
    assert!(!collects, "a sword waits for its owner's loot");
    // Loot (cube): the cube's collection by the admin, then its bag's change and the notice.
    let loot = wire::WorldNetEvent {
        entity_id: own,
        params: trove_codec::Blob::new(
            "NetEventParams",
            troved::world::net_event::encode_params(&[troved::world::net_event::Param::Int64(
                i64::try_from(cube).unwrap(),
            )]),
        ),
        event_name: "Loot".to_owned(),
        ..Default::default()
    }
    .to_raw();
    admin.world.send(&loot).await;
    let mut collected = false;
    let mut bag = false;
    let mut noticed = false;
    while !(collected && bag && noticed) {
        let message = admin.world.next().await;
        let entity = message.field(0).and_then(|f| f.value.as_int());
        if message.type_id == wire::WorldEntityUpdate::TYPE_ID {
            let Some(run) = message.field(1).and_then(|f| f.value.as_bytes()) else {
                continue;
            };
            let Ok(update) = UpdateView::parse_lenient(run) else {
                continue;
            };
            if entity == Some(i128::from(cube)) && update.component(0x00).is_some() {
                collected = true;
            }
            if entity == Some(i128::from(own)) && update.component(0x196).is_some() {
                assert!(collected, "the bag's change after the cube's collection");
                bag = true;
            }
        } else if message.type_id == wire::WorldNetEvent::TYPE_ID {
            let event = wire::WorldNetEvent::from_raw(&message).unwrap();
            if event.event_name == protocol::QUEUED_TEXT {
                noticed = true;
            }
        }
    }
    // A potion collects itself: its cube flies at once.
    assert_eq!(
        command(&mut admin.as_conn, &format!("!drop {POTION} 3")).await,
        format!("Dropped 3 of {POTION}.")
    );
    let (_, collects) = loop {
        let message = admin.world.next().await;
        if let Some(found) = cube_spawn(&message) {
            break found;
        }
    };
    assert!(collects);
    // Nothing is left to loot: a Loot (0) changes nothing and the world stays quiet of cubes.
    assert_eq!(
        command(&mut admin.as_conn, "!drop item/zq_nothing").await,
        "The game has no item item/zq_nothing."
    );
}
