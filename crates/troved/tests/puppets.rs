//! What a real client is shown of a visible puppet's actions, through `trovectl puppet act`'s
//! admin method: its chat lines on the AS connection (over its head on the say channel), its
//! emotes, swings, jumps, walks and class switches as another player's on the world connection,
//! and nothing of a hidden puppet.

mod support;

use std::collections::BTreeMap;
use std::time::Duration;

use trove_admin::results::PuppetStatus;
use trove_admin::{
    AccountId, AccountRef, ChatChannel, ChatText, ClassName, DisplayName, Emote, EntityRef,
    PuppetActParams, PuppetAction, PuppetAddParams, PuppetParams, Request,
};
use trove_codec::RawMessage;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use troved::reading::{self, PlayerLine};
use troved::world::net_event::Param;

use support::*;

const PLAYER: u64 = 900_000_000_000_501;
const PUPPET_ACCOUNT: u64 = 900_000_000_000_502;
const HIDDEN_ACCOUNT: u64 = 900_000_000_000_503;
const FRIEND_ACCOUNT: u64 = 900_000_000_000_504;

async fn add(harness: &Harness, account: u64, visible: bool) -> PuppetStatus {
    harness
        .admin()
        .await
        .call_as(&Request::PuppetAdd(PuppetAddParams {
            account: AccountRef::Id(AccountId(account)),
            world: None,
            name: visible.then(|| DisplayName::new("Dummy").unwrap()),
            visible,
        }))
        .await
        .unwrap()
}

async fn act(harness: &Harness, puppet: u32, action: PuppetAction) -> PuppetStatus {
    harness
        .admin()
        .await
        .call_as(&Request::PuppetAct(PuppetActParams { puppet, action }))
        .await
        .unwrap()
}

async fn status(harness: &Harness, puppet: u32) -> PuppetStatus {
    harness
        .admin()
        .await
        .call_as(&Request::PuppetStatus(PuppetParams { puppet }))
        .await
        .unwrap()
}

/// The next net event named `name` about `actor`, skipping everything else; its parameters.
async fn until_event(conn: &mut Client, actor: u64, name: &str) -> Vec<Param> {
    loop {
        let message = conn.next().await;
        if message.type_id != wire::WorldNetEvent::TYPE_ID {
            continue;
        }
        let (who, event, params) = server_event(&message);
        if who == actor && event == name {
            return params;
        }
    }
}

/// The health shown by each `SetHealthLocal` of the next hit on `actor`: up to its `DamageReceived`.
async fn healths_of_hit(conn: &mut Client, actor: u64) -> Vec<Vec<Param>> {
    let mut healths = Vec::new();
    loop {
        let message = conn.next().await;
        if message.type_id != wire::WorldNetEvent::TYPE_ID {
            continue;
        }
        let (who, event, params) = server_event(&message);
        if who == actor && event == "SetHealthLocal" {
            healths.push(params);
        } else if who == actor && event == "DamageReceived" {
            return healths;
        }
    }
}

/// The next player line on the AS connection, skipping everything else.
async fn until_line(conn: &mut Client) -> PlayerLine {
    loop {
        let message: RawMessage = conn.next().await;
        if let Some(line) = reading::parse_player_line(&message) {
            return line;
        }
    }
}

/// The movement keys and locomotion state of the next input update about `actor`.
async fn until_input(conn: &mut Client, actor: u64) -> (i64, i64) {
    loop {
        if let Some((who, keys, state)) = reading::parse_input_update(&conn.next().await)
            && who == actor
        {
            return (keys, state);
        }
    }
}

/// The velocity of the next `SetVelocity` about `actor`.
async fn until_velocity(conn: &mut Client, actor: u64) -> [f32; 3] {
    match until_event(conn, actor, "SetVelocity").await.as_slice() {
        [Param::Vec3f(velocity)] => *velocity,
        other => panic!("SetVelocity params {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_sees_a_visible_puppet_speak_emote_swing_jump_walk_and_switch() {
    let harness = Harness::start().await;
    assert_eq!(harness.allow_and_skip(PLAYER, "Watcher").await, 1);
    assert_eq!(harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await, 2);
    assert_eq!(harness.allow_and_skip(HIDDEN_ACCOUNT, "Hidden").await, 3);
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, 2, true).await;
    let (id, entity) = (puppet.id, puppet.entity);
    let (shown, ..) = expect_arrival(&mut player.world).await;
    assert_eq!(shown, entity);

    // A line on the say channel: the client's AS connection gets it in the player form, from the
    // name the puppet is shown under, on the say channel of the client's world.
    let said = act(
        &harness,
        id,
        PuppetAction::Say {
            text: ChatText::new("hello there").unwrap(),
            channel: ChatChannel::Say,
        },
    )
    .await;
    let note = said.note.unwrap();
    assert!(note.contains("say channel to 1 player(s)"), "{note}");
    assert!(
        !note.contains("hello"),
        "the note leaves the line out: {note}"
    );
    let world_id = player.assignment.world_id;
    assert_eq!(
        until_line(&mut player.as_conn).await,
        PlayerLine {
            sender: "Dummy".to_owned(),
            text: "hello there".to_owned(),
            channel: format!("$Channel_Say#{world_id}"),
        }
    );
    act(
        &harness,
        id,
        PuppetAction::Say {
            text: ChatText::new("to all").unwrap(),
            channel: ChatChannel::World,
        },
    )
    .await;
    let line = until_line(&mut player.as_conn).await;
    assert_eq!(line.channel, format!("$Channel_World#{world_id}"));

    // An emote: StartEmote with the client's number, 3 for the wave.
    act(&harness, id, PuppetAction::Emote { emote: Emote::Wave }).await;
    assert_eq!(
        until_event(&mut player.world, entity, "StartEmote").await,
        [Param::Int(3)]
    );

    // A held attack: the begin of its basic attack, by the id its entity gives it, then the end.
    act(&harness, id, PuppetAction::Attack { seconds: 0.5 }).await;
    let begun = until_event(&mut player.world, entity, "BeginInteraction").await;
    let [Param::Int64(subject)] = begun.as_slice() else {
        panic!("BeginInteraction params {begun:?}");
    };
    assert!(*subject > 0 && *subject != i64::try_from(entity).unwrap());
    // The attack key (16) goes with the begin, as the official relay sent it, and goes away with
    // the end; standing, the locomotion state stays 8.
    assert_eq!(until_input(&mut player.world, entity).await, (16, 8));
    assert!(
        until_event(&mut player.world, entity, "EndInteraction")
            .await
            .is_empty()
    );
    assert_eq!(until_input(&mut player.world, entity).await, (0, 8));

    // A jump: its begin, an upward velocity, its end, and the landing, a stop.
    act(&harness, id, PuppetAction::Jump).await;
    assert_eq!(
        until_event(&mut player.world, entity, "BeginJumpWithId").await,
        [Param::Int64(1)]
    );
    let up = until_velocity(&mut player.world, entity).await;
    assert!(up[1] > 0.0, "{up:?}");
    assert_eq!(
        until_event(&mut player.world, entity, "EndJumpWithId").await,
        [Param::Int64(1)]
    );
    while until_velocity(&mut player.world, entity).await != [0.0; 3] {}

    // A walk 3 blocks along +x: it faces +x (a yaw of 90°) and takes forward, locomotion state
    // 2, in one frame; it walks, SetVelocity along the ground; it lets go (8) where its slide
    // ends at the point, and stops there, SetVelocity 0.
    let at = puppet.position;
    act(
        &harness,
        id,
        PuppetAction::Goto {
            x: at[0] + 3.0,
            y: at[1],
            z: at[2],
        },
    )
    .await;
    let facing = until_event(&mut player.world, entity, "SetRotationLocal").await;
    let [Param::Quat([qx, qy, qz, qw])] = facing.as_slice() else {
        panic!("SetRotationLocal params {facing:?}");
    };
    let half = std::f32::consts::FRAC_PI_4;
    assert!(
        qx.abs() < 1e-6 && qz.abs() < 1e-6 && (qy - half.sin()).abs() < 1e-4,
        "{facing:?}"
    );
    assert!((qw - half.cos()).abs() < 1e-4, "{facing:?}");
    assert_eq!(until_input(&mut player.world, entity).await, (1, 2));
    let walking = until_velocity(&mut player.world, entity).await;
    assert!(walking[0] > 1.0 && walking[1] == 0.0, "{walking:?}");
    assert_eq!(until_input(&mut player.world, entity).await, (0, 8));
    while until_velocity(&mut player.world, entity).await != [0.0; 3] {}

    // A class switch: the others' update of the puppet's entity, 6 for the icemage.
    let switched = act(
        &harness,
        id,
        PuppetAction::Class {
            class: ClassName::new("icemage").unwrap(),
        },
    )
    .await;
    assert_eq!(
        switched.note.as_deref(),
        Some("granted icemage and switched to it")
    );
    loop {
        let message = player.world.next().await;
        if let Some(update) = reading::parse_class_update(&message) {
            assert_eq!(update, (entity, 6));
            break;
        }
    }
    let refused = harness
        .admin()
        .await
        .call(&Request::PuppetAct(PuppetActParams {
            puppet: id,
            action: PuppetAction::Class {
                class: ClassName::new("wizard").unwrap(),
            },
        }))
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("no class wizard"), "{refused}");

    // It follows the client's player by the name it has, in any case.
    let following = act(
        &harness,
        id,
        PuppetAction::Follow {
            entity: EntityRef::Name(DisplayName::new("wATCHER").unwrap()),
        },
    )
    .await;
    assert_eq!(following.mode, "following");
    let nobody = harness
        .admin()
        .await
        .call(&Request::PuppetAct(PuppetActParams {
            puppet: id,
            action: PuppetAction::Follow {
                entity: EntityRef::Name(DisplayName::new("Nobody").unwrap()),
            },
        }))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        nobody.contains("no player of its world has that name"),
        "{nobody}"
    );

    // Wandering is a mode.
    let wandering = act(&harness, id, PuppetAction::Wander { radius: 3.0 }).await;
    assert_eq!(wandering.mode, "wandering");
    act(&harness, id, PuppetAction::Stop).await;

    // A hidden puppet speaks to nobody: the client is never told of it.
    // Its account named by its display name.
    let hidden: PuppetStatus = harness
        .admin()
        .await
        .call_as(&Request::PuppetAdd(PuppetAddParams {
            account: AccountRef::Name(DisplayName::new("hidden").unwrap()),
            world: None,
            name: None,
            visible: false,
        }))
        .await
        .unwrap();
    assert_eq!(hidden.account, AccountId(3));
    let said = act(
        &harness,
        hidden.id,
        PuppetAction::Say {
            text: ChatText::new("unheard").unwrap(),
            channel: ChatChannel::World,
        },
    )
    .await;
    assert!(said.note.unwrap().contains("nobody heard it"));
    player.as_conn.stays_open(Duration::from_millis(300)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_is_granted_a_class_its_account_does_not_own() {
    // Classes are owned: a new account owns the starter class alone.
    let harness = Harness::start_with(Options {
        content: Some(std::sync::Arc::new(
            troved::HubEntry::synthetic(Some(support::entry::STARTER)).unwrap(),
        )),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let puppet = add(&harness, 1, false).await;
    let class = |name: &str| PuppetAction::Class {
        class: ClassName::new(name).unwrap(),
    };
    let note = |status: PuppetStatus| status.note.unwrap();
    assert_eq!(
        note(act(&harness, puppet.id, class("shadowhunter")).await),
        "granted shadowhunter and switched to it"
    );
    // Owned now, as the starter is: a plain switch, then nothing to do.
    assert_eq!(
        note(act(&harness, puppet.id, class("knight")).await),
        "switched to knight"
    );
    assert_eq!(
        note(act(&harness, puppet.id, class("shadowhunter")).await),
        "switched to shadowhunter"
    );
    assert_eq!(
        note(act(&harness, puppet.id, class("shadowhunter")).await),
        "already shadowhunter"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_killed_in_pvp_respawns_by_itself() {
    use trove_admin::results::WorldPvpReport;
    use trove_admin::{WorldName, WorldPvpParams, WorldRef};
    use trove_codec::Blob;
    use troved::world::net_event;

    let harness = Harness::start().await;
    assert_eq!(harness.allow_and_skip(PLAYER, "Watcher").await, 1);
    assert_eq!(harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await, 2);
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, 2, true).await;
    let (shown, ..) = expect_arrival(&mut player.world).await;
    assert_eq!(shown, puppet.entity);
    let pvp: WorldPvpReport = harness
        .admin()
        .await
        .call_as(&Request::WorldPvp(WorldPvpParams {
            world: WorldRef::Name(WorldName::new("hub").unwrap()),
            enabled: true,
        }))
        .await
        .unwrap();
    assert!(pvp.world.pvp);

    // The player's class abilities at the spawn, where the puppet stands too, until it dies.
    let ability = |counter: i64| {
        wire::WorldNetEvent {
            entity_id: player.entity,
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
        .to_raw()
    };
    let mut dead = false;
    for counter in 1..=12 {
        player.world.send(&ability(counter)).await;
        // A death's hit shows 0 alone, a save's 0 and then 1.
        let healths = healths_of_hit(&mut player.world, puppet.entity).await;
        if healths == [[Param::Int64(0)]] {
            dead = true;
            break;
        }
    }
    assert!(dead, "the puppet still lives after twelve abilities");
    until_event(&mut player.world, puppet.entity, "OnPlayerDeath").await;
    // respawn_delay later it asks to respawn, as a client does, and the player sees it live again.
    let combat = trove_world::data::Data::builtin().tuning().combat.clone();
    let died = std::time::Instant::now();
    until_event(&mut player.world, puppet.entity, "OnPlayerResurrect").await;
    assert!(died.elapsed() >= combat.respawn_delay - Duration::from_millis(200));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppets_ally_comes_beside_it_and_goes_when_taken_off() {
    use trove_admin::{CollectionKindName, PrefabPath};
    use trove_content::tables::{Equip, ItemCatalog, ItemDef};
    use troved::world::content::SYNTHETIC_MARK;

    // A made-up ally of the synthetic builder's, its NPC prefab named in its 0x9A.
    let pet = format!("collections/pet/{SYNTHETIC_MARK}_1");
    let npc = format!("collections/pet/{SYNTHETIC_MARK}_1_npc");
    let items = ItemCatalog::from_items(vec![ItemDef {
        category: "Collections".into(),
        equip: Some(Equip {
            slot_type: 11,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ally_npc: Some(npc.clone()),
        ..ItemDef::new(&pet)
    }]);
    let content = std::sync::Arc::new(
        std::sync::Arc::unwrap_or_clone(troved::world::tables::placeholder()).with_items(items),
    );
    let harness = Harness::start_with(Options {
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    assert_eq!(harness.allow_and_skip(PLAYER, "Watcher").await, 1);
    assert_eq!(harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await, 2);
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, 2, true).await;
    expect_arrival(&mut player.world).await;
    let choose = |on: bool| {
        let collection = CollectionKindName::Ally;
        let prefab = PrefabPath::new(pet.clone()).unwrap();
        if on {
            PuppetAction::Choose { collection, prefab }
        } else {
            PuppetAction::Unchoose { collection, prefab }
        }
    };
    let status = act(&harness, puppet.id, choose(true)).await;
    assert_eq!(status.note.as_deref(), Some("chosen"));
    // The player sees the ally come from its NPC prefab.
    let ally = loop {
        let message: RawMessage = player.world.next().await;
        if message.type_id == wire::WorldSpawnEntity::TYPE_ID
            && message
                .field(2)
                .and_then(|f| f.value.as_bytes())
                .map(|b| &b[..])
                == Some(npc.as_bytes())
        {
            break message.field(0).unwrap().value.as_int().unwrap();
        }
    };
    let status = act(&harness, puppet.id, choose(false)).await;
    assert_eq!(status.note.as_deref(), Some("taken off"));
    loop {
        let message: RawMessage = player.world.next().await;
        if message.type_id == wire::WorldEntityPosition::TYPE_ID
            && message.field(0).and_then(|f| f.value.as_int()) == Some(ally)
        {
            break;
        }
    }
}

/// The messages `conn` gets until `found` finds something in one, which ends them; what it
/// found. Panics past three [`TIMEOUT`]s.
async fn until_found<T>(
    conn: &mut Client,
    found: impl Fn(&RawMessage) -> Option<T>,
) -> (Vec<RawMessage>, T) {
    let deadline = std::time::Instant::now() + TIMEOUT * 3;
    let mut seen = Vec::new();
    loop {
        assert!(std::time::Instant::now() < deadline, "not found in time");
        let message = conn.next().await;
        if let Some(it) = found(&message) {
            return (seen, it);
        }
        seen.push(message);
    }
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_chloromancers_gatling`. A puppet of the install's chloromancer, the starter class,
/// throws its Green Gatling at a mob beside it (chloromancer step C8). The player sees the plant
/// born, heal up to full, use its slot once full, hurt the mob as its attacker, and go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_chloromancers_gatling_grows_shoots_a_mob_and_goes() {
    use trove_admin::{MobName, MobSpawnParams, PrefabPath};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let base = BaseStats::of(trove_world::data::Data::builtin());
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let chloromancer = 13;
    let harness = Harness::start_with(Options {
        content: Some(std::sync::Arc::new(
            troved::HubEntry::synthetic_with(players, Some(chloromancer)).unwrap(),
        )),
        mobs: Some(std::sync::Arc::new(MobCatalog::of(
            &content.prefabs,
            &content.data,
        ))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    let watcher = harness.allow_and_skip(PLAYER, "Watcher").await;
    harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, 2, true).await;
    // Its own Mini Bloom's add comes first: a 0x12C with a particle effect is told.
    until_found(&mut player.world, reading::parse_player_full_data).await;
    let spawn = Request::MobSpawn(MobSpawnParams {
        account: AccountRef::Id(AccountId(watcher)),
        mob: MobName::new("fae").unwrap(),
        count: 1,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&spawn).await.unwrap();
    let spawned = |path: &'static str| {
        move |message: &RawMessage| {
            let shown = reading::parse_object_spawn(message)?;
            shown.asset_path.as_deref()?.contains(path).then_some(shown)
        }
    };
    let (_, mob) = until_found(&mut player.world, spawned("npc/")).await;

    let seedling = PrefabPath::new("abilities/chloromancer/seedling").unwrap();
    let throw = PuppetAction::Ability {
        path: Some(seedling),
        aim: mob.position,
    };
    act(&harness, puppet.id, throw).await;
    let (_, plant) = until_found(&mut player.world, spawned("gatling_plant")).await;
    let event = |actor: u64, name: &'static str| {
        move |message: &RawMessage| {
            let is_event = message.type_id == wire::WorldNetEvent::TYPE_ID;
            let (who, event, params) = is_event.then(|| server_event(message))?;
            (who == actor && event == name).then_some(params)
        }
    };
    // It heals from 1 to its 100 on its own timer, and once full it uses its shot.
    let (grown, _) = until_found(&mut player.world, event(plant.entity, "UseItemInSlot")).await;
    let heals: Vec<Vec<Param>> = grown
        .iter()
        .filter_map(event(plant.entity, "SetHealthLocal"))
        .collect();
    assert!(heals.len() >= 5, "{} heals", heals.len());
    assert_eq!(
        heals.last().map(Vec::as_slice),
        Some(&[Param::Int64(100)][..])
    );
    // Its bullets hurt the mob, the plant its attacker; then it goes.
    let plant_id = Param::Int64(plant.entity as i64);
    let hurt = |message: &RawMessage| {
        let params = event(mob.entity, "DamageReceived")(message)?;
        (params.get(1) == Some(&plant_id)).then_some(())
    };
    until_found(&mut player.world, hurt).await;
    let gone = |message: &RawMessage| {
        (reading::parse_object_despawn(message) == Some(plant.entity)).then_some(())
    };
    until_found(&mut player.world, gone).await;
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_boomeranger`. A puppet of the install's Boomeranger, listed since step A9, swaps from a
/// bow to a melee weapon, and LMB, RMB and key 1 on each hurt a mob spawned beside it by that
/// variant's own numbers, its physical damage the least the three show, or a critical hit of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_boomeranger_deals_each_variants_own_damage_on_either_weapon() {
    use trove_admin::{GearGrantParams, LevelSetParams, MobName, PrefabPath, StatGiven, StatName};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const REVAMP: &str = "abilities/adventurer/revamp";
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let base = BaseStats::of(trove_world::data::Data::builtin());
    let players = PlayerBuilder::load(&install, base)
        .expect("the classes load")
        .with_world(&content);
    let boomeranger = 9;
    let harness = Harness::start_with(Options {
        content: Some(std::sync::Arc::new(
            troved::HubEntry::synthetic_with(players, Some(boomeranger)).unwrap(),
        )),
        mobs: Some(std::sync::Arc::new(MobCatalog::of(
            &content.prefabs,
            &content.data,
        ))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let _player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, account, true).await;
    let mut admin = harness.admin().await;
    let owner = AccountRef::Id(AccountId(account));
    let level = Request::LevelSet(LevelSetParams {
        account: owner.clone(),
        level: 10,
        class: None,
    });
    let _: serde_json::Value = admin.call_as(&level).await.unwrap();
    // A class switch reads its bar anew, the level's unlocks on it.
    let class = ClassName::new("adventurer").unwrap();
    act(&harness, puppet.id, PuppetAction::Class { class }).await;
    // What a critical hit makes of a hit: this puppet's stat 22, 84.
    const CRITICAL: f32 = 1.84;
    // Every stat given, so that a weapon rolls none.
    let stats = [
        StatName::PhysicalDamage,
        StatName::MaximumHealth,
        StatName::Stability,
        StatName::Light,
        StatName::Jump,
    ]
    .map(|stat| StatGiven {
        stat,
        amount: Some(2_000.0),
    });
    // Each weapon's three, the basic attack first: its factor and flat damage.
    let weapons = [
        (
            "equipment/adventure/weapon_bow_clubits_01",
            [
                ("basic_attack", 2.0, 250),
                ("bomb", 8.5, 50),
                ("boomerang", 6.5, 50),
            ],
        ),
        (
            "equipment/adventure/weapon_1h_sword_clubits_01",
            [
                ("basic_attack", 2.0, 300),
                ("bomb", 3.5, 50),
                ("boomerang", 10.0, 12),
            ],
        ),
    ];
    for (weapon, uses) in weapons {
        let prefab = PrefabPath::new(weapon).unwrap();
        let grant = Request::GearGrant(GearGrantParams {
            account: owner.clone(),
            prefab: Some(prefab.clone()),
            item_type: None,
            rarity: None,
            level: None,
            stats: stats.to_vec(),
            style: None,
            unchecked: true,
        });
        let _: serde_json::Value = admin.call_as(&grant).await.unwrap();
        let equipped = act(&harness, puppet.id, PuppetAction::Equip { prefab }).await;
        assert_eq!(equipped.note.as_deref(), Some("equipped"));
        let mut hits = Vec::new();
        for (key, factor, flat) in uses {
            let spawn = PuppetAction::Spawn {
                mob: MobName::new("fae").unwrap(),
                count: 1,
            };
            act(&harness, puppet.id, spawn).await;
            // It stands off, then lets the mob come to it, and faces it.
            let [x, y, z] = status(&harness, puppet.id).await.position;
            let x = x + 6.0;
            act(&harness, puppet.id, PuppetAction::Teleport { x, y, z }).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
            let before = status(&harness, puppet.id).await;
            let mob = before.mobs.iter().find(|mob| !mob.dying).expect("the mob");
            let [mob_x, mob_y, mob_z] = mob.position;
            let [x, _, z] = before.position;
            let face = PuppetAction::Face {
                yaw_degrees: (mob_x - x).atan2(mob_z - z).to_degrees(),
            };
            act(&harness, puppet.id, face).await;
            // A bomb goes down at its feet, where the mob comes; the rest at the mob's middle.
            let aim = if key == "bomb" {
                before.position
            } else {
                [mob_x, mob_y + 1.0, mob_z]
            };
            let path = PrefabPath::new(format!("{REVAMP}/{key}")).unwrap();
            let use_ = PuppetAction::Ability {
                path: Some(path),
                aim: Some(aim),
            };
            act(&harness, puppet.id, use_).await;
            let deadline = std::time::Instant::now() + TIMEOUT;
            let dealt = loop {
                let now = status(&harness, puppet.id).await;
                let hits = now.hits_dealt - before.hits_dealt;
                if hits > 0 {
                    break (now.damage_dealt - before.damage_dealt) / hits as i64;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "{weapon} {key}: no hit"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            };
            hits.push((key, factor, flat, dealt as f32));
        }
        let stat = hits
            .iter()
            .map(|(_, factor, flat, dealt)| (dealt - *flat as f32) / factor)
            .fold(f32::MAX, f32::min);
        for (key, factor, flat, dealt) in hits {
            let want = stat * factor + flat as f32;
            let near = |hit: f32| (dealt - hit).abs() <= 3.0;
            assert!(
                near(want) || near(want * CRITICAL),
                "{weapon} {key}: {dealt}, not {want}"
            );
        }
        // Past the buffs of the boomerang's catch.
        tokio::time::sleep(Duration::from_secs(7)).await;
    }
}

/// A fae spawned beside `puppet`, once the nearest living mob has come within 3 blocks of it; the
/// puppet faces that mob, which it returns.
async fn mob_beside(harness: &Harness, puppet: u32) -> trove_admin::results::SeenMob {
    let fae = trove_admin::MobName::new("fae").unwrap();
    act(harness, puppet, PuppetAction::Spawn { mob: fae, count: 1 }).await;
    let deadline = std::time::Instant::now() + TIMEOUT;
    loop {
        let now = status(harness, puppet).await;
        if let Some(mob) = now
            .mobs
            .iter()
            .find(|mob| !mob.dying && mob.distance <= 3.0)
        {
            let ([x, _, z], [mob_x, _, mob_z]) = (now.position, mob.position);
            let yaw_degrees = (mob_x - x).atan2(mob_z - z).to_degrees();
            act(harness, puppet, PuppetAction::Face { yaw_degrees }).await;
            return mob.clone();
        }
        assert!(std::time::Instant::now() < deadline, "no mob came");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The damage of each hit of one use of `path` by `puppet`, aimed at `mob`'s middle, once it hit.
async fn dealt_on(
    harness: &Harness,
    puppet: u32,
    path: &str,
    mob: &trove_admin::results::SeenMob,
) -> f32 {
    let before = status(harness, puppet).await;
    let [x, y, z] = mob.position;
    let path = Some(trove_admin::PrefabPath::new(path).unwrap());
    let aim = Some([x, y + 1.0, z]);
    act(harness, puppet, PuppetAction::Ability { path, aim }).await;
    let deadline = std::time::Instant::now() + TIMEOUT;
    loop {
        let now = status(harness, puppet).await;
        let hits = now.hits_dealt - before.hits_dealt;
        if hits > 0 {
            return (now.damage_dealt - before.damage_dealt) as f32 / hits as f32;
        }
        assert!(std::time::Instant::now() < deadline, "no hit");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The mob and the target of a chase `message` shows, as a client reads it: the mob's 0x76 state
/// key 2 and the target in 0x56 f8.
fn chase(message: &RawMessage) -> Option<(u64, u64)> {
    use trove_entity::{UpdateView, Val};
    let update = wire::WorldEntityUpdate::from_raw(message).ok()?;
    let view = UpdateView::parse_lenient(&update.state).ok()?;
    let Val::Int(2) = view.component(0x76)?.get(0, 0)? else {
        return None;
    };
    let Val::I64(target) = view.component(0x56)?.field(8)? else {
        return None;
    };
    Some((
        update.entity_or_container_id as u64,
        u64::try_from(target).ok()?,
    ))
}

/// What `message` changes of `holder`'s effect map `map` (0x102 f0 or f1).
fn effects_of(message: &RawMessage, holder: u64, map: u64) -> Option<trove_entity::Patch> {
    let update = wire::WorldEntityUpdate::from_raw(message).ok()?;
    let view = trove_entity::UpdateView::parse(&update.state).ok()?;
    (update.entity_or_container_id as u64 == holder).then_some(())?;
    view.component(0x102)?.patch(0, map)
}

/// The id of the first entry of the effect `path` that `log` adds to `holder`'s effect map `map`.
fn added_to(log: &[RawMessage], holder: u64, map: u64, path: &str) -> Option<u64> {
    use trove_entity::{Change, Val};
    let changes = log.iter().filter_map(|m| effects_of(m, holder, map));
    let mut entries = changes.flat_map(|patch| patch.entries);
    entries.find_map(|(id, change)| match change {
        Change::Replace(Val::Obj(entry)) => match entry.get(0, 0)? {
            Val::Prefab { path: held, .. } if held == path => Some(id),
            _ => None,
        },
        _ => None,
    })
}

/// Whether `log` removes the entry `id` from `holder`'s effect map `map`.
fn removed_from(log: &[RawMessage], holder: u64, map: u64, id: u64) -> bool {
    let mut changes = log.iter().filter_map(|m| effects_of(m, holder, map));
    changes.any(|patch| patch.removed.contains(&id))
}

/// The messages `conn` gets until `done` holds of them all. Panics past a [`TIMEOUT`].
async fn until_all(conn: &mut Client, done: impl Fn(&[RawMessage]) -> bool) -> Vec<RawMessage> {
    let (deadline, mut log) = (std::time::Instant::now() + TIMEOUT, Vec::new());
    while !done(&log) {
        assert!(std::time::Instant::now() < deadline, "not all seen in time");
        log.push(conn.next().await);
    }
    log
}

/// The `SetCombatEnergyLocal`s `puppet` got so far.
async fn energy_told(harness: &Harness, puppet: u32) -> u64 {
    let status = status(harness, puppet).await;
    let name = "SetCombatEnergyLocal";
    let told = status.received.iter().find(|m| m.name == name);
    told.map_or(0, |told| told.count)
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_neon_ninja`. A puppet of the install's neon ninja, listed since step NN9, away from
/// the watcher so that the mobs take it, swings its sword at three faes spawned beside it, a star
/// each. Its Shadow Flip, whose cost of 20 the route check pins, tells its owner its energy, adds a
/// star at 3, hides it and leaves a decoy that a fae chasing it turns to. Its click then throws the
/// third tier's shuriken, whose hit deals ×9.75 of the damage stat that the sword's ×2.85 + 250
/// shows, or a critical hit of it; the stars go to 0 and the stealth ends with them, before it
/// would run out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_neon_ninja_fills_its_stars_flips_to_a_decoy_and_throws_the_third_tier() {
    use trove_admin::{GearGrantParams, LevelSetParams, PrefabPath, StatGiven, StatName};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const NINJA: &str = "abilities/neonninja";
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let base = BaseStats::of(trove_world::data::Data::builtin());
    let players = PlayerBuilder::load(&install, base)
        .expect("the classes load")
        .with_world(&content);
    let ninja = 4;
    let harness = Harness::start_with(Options {
        content: Some(std::sync::Arc::new(
            troved::HubEntry::synthetic_with(players, Some(ninja)).unwrap(),
        )),
        mobs: Some(std::sync::Arc::new(MobCatalog::of(
            &content.prefabs,
            &content.data,
        ))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, account, true).await;
    let owner = AccountRef::Id(AccountId(account));
    let level = Request::LevelSet(LevelSetParams {
        account: owner.clone(),
        level: 10,
        class: None,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    let class = ClassName::new("neonninja").unwrap();
    act(&harness, puppet.id, PuppetAction::Class { class }).await;
    // A sword with every stat given, so that it rolls none; the shuriken wants a weapon.
    let stats = [
        StatName::PhysicalDamage,
        StatName::MaximumHealth,
        StatName::Stability,
        StatName::Light,
        StatName::Jump,
    ]
    .map(|stat| StatGiven {
        stat,
        amount: Some(2_000.0),
    });
    let prefab = PrefabPath::new("equipment/adventure/weapon_1h_sword_clubits_01").unwrap();
    let grant = Request::GearGrant(GearGrantParams {
        account: owner,
        prefab: Some(prefab.clone()),
        item_type: None,
        rarity: None,
        level: None,
        stats: stats.to_vec(),
        style: None,
        unchecked: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
    let equipped = act(&harness, puppet.id, PuppetAction::Equip { prefab }).await;
    assert_eq!(equipped.note.as_deref(), Some("equipped"));
    let [x, y, z] = status(&harness, puppet.id).await.position;
    let away = PuppetAction::Teleport { x: x + 24.0, y, z };
    act(&harness, puppet.id, away).await;

    let sword = format!("{NINJA}/basic_attack");
    let mut swung = Vec::new();
    for _ in 0..3 {
        let mob = mob_beside(&harness, puppet.id).await;
        swung.push(dealt_on(&harness, puppet.id, &sword, &mob).await);
    }
    let stars = |message: &RawMessage| {
        let is_event = message.type_id == wire::WorldNetEvent::TYPE_ID;
        let (who, event, params) = is_event.then(|| server_event(message))?;
        match (event.as_str(), params.as_slice()) {
            ("OnFuelChanged", [Param::Uint(2), Param::F32(old), Param::F32(new)]) => {
                (who == puppet.entity).then_some((*old, *new))
            }
            _ => None,
        }
    };
    until_found(&mut player.world, |message| {
        stars(message).filter(|(_, new)| *new == 3.0)
    })
    .await;

    let chaser = mob_beside(&harness, puppet.id).await;
    let chasing = (chaser.entity, puppet.entity);
    until_found(&mut player.world, |m| chase(m).filter(|it| *it == chasing)).await;
    let before = energy_told(&harness, puppet.id).await;
    let flip = PrefabPath::new(format!("{NINJA}/shadow_flip")).unwrap();
    let flip = PuppetAction::Ability {
        path: Some(flip),
        aim: None,
    };
    let flipped = std::time::Instant::now();
    act(&harness, puppet.id, flip).await;
    let deadline = std::time::Instant::now() + TIMEOUT;
    while energy_told(&harness, puppet.id).await == before {
        assert!(std::time::Instant::now() < deadline, "no energy told");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let thrown = dealt_on(&harness, puppet.id, &sword, &chaser).await;
    // What the watcher was shown, up to the stars' end and the stealth's.
    let shown = format!("{NINJA}/shadow_flip_effect_spawn");
    let stealth = |log: &[RawMessage]| added_to(log, puppet.entity, 1, &shown);
    let ended = |log: &[RawMessage], id| removed_from(log, puppet.entity, 1, id);
    // When the watcher first sees the stars' end and the stealth's.
    let (mut log, mut emptied, mut unhidden) = (Vec::new(), None, None);
    let deadline = std::time::Instant::now() + TIMEOUT;
    while emptied.is_none() || unhidden.is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the throw's end not shown"
        );
        log.push(player.world.next().await);
        let now = Some(std::time::Instant::now());
        if emptied.is_none() && log.iter().any(|m| stars(m) == Some((3.0, 0.0))) {
            emptied = now;
        }
        if unhidden.is_none() && stealth(&log).is_some_and(|id| ended(&log, id)) {
            unhidden = now;
        }
    }
    // The throw ends the stealth: within 2 s of the flip it comes with the stars' end, where the
    // stealth would run out on its own 2.5 s after the flip.
    let (emptied, unhidden) = (emptied.unwrap(), unhidden.unwrap());
    assert!(emptied.duration_since(flipped) < Duration::from_secs(2));
    assert!(unhidden.saturating_duration_since(emptied) < Duration::from_millis(500));
    let at = |found: &dyn Fn(&RawMessage) -> bool| log.iter().position(found).expect("shown");
    let spawned = |name: &'static str| {
        move |m: &RawMessage| {
            let path = reading::parse_object_spawn(m).and_then(|shown| shown.asset_path);
            path.is_some_and(|path| path.contains(name))
        }
    };
    // The flip's star at 3, the decoy, and the fae that chased the puppet turning to it.
    let decoy = at(&spawned("shadow_flip_effect_decoy"));
    let decoy_id = reading::parse_object_spawn(&log[decoy]).unwrap().entity;
    assert!(at(&|m| stars(m) == Some((3.0, 3.0))) < decoy);
    assert!(decoy < at(&|m| chase(m) == Some((chaser.entity, decoy_id))));
    // The third tier's bullet, then the stars' end.
    let bullet = at(&spawned("shadow_flip_effect_bullet_3"));
    assert!(bullet < at(&|m| stars(m) == Some((3.0, 0.0))));
    // Its hit is ×9.75 of the damage stat each swing's ×2.85 + 250 shows, or a critical hit of it
    // (the tier's f25 1.5; stat 22 the Boomeranger puppet's 84, the same sword, stats and level,
    // since neither class's level stats add to it before level 30, FACT the install).
    let stat = swung
        .iter()
        .map(|dealt| (dealt - 250.0) / 2.85)
        .fold(f32::MAX, f32::min);
    let want = stat * 9.75;
    let near = |hit: f32| (thrown - hit).abs() <= 3.0;
    assert!(
        near(want) || near(want * (1.0 + 0.84 * 1.5)),
        "{thrown}, not {want}"
    );
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_gunslinger`. A level 3 puppet of the install's gunslinger, listed since step GS7, with
/// a pistol, dealing a hundredth, away from the watcher. Its right mouse held to a full charge
/// fires the full tier's bullet at 150, whose explosion follows and leaves the weakness on the fae,
/// and its hit gives it the slow fall alone; the shot tells it its energy. Three basic shots that hit put the slow fall
/// and +100 Stability on it, Blast Jump its own pair, the explosion under it and its energy, and a
/// dodge then takes both slow falls off and leaves the Stability. What each use spends, 40 and
/// 65, trove-content's census pins.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_gunslinger_charges_a_full_shot_slows_its_fall_blasts_and_dodges() {
    use trove_admin::{GearGrantParams, LevelSetParams, PrefabPath};
    use trove_entity::{UpdateView, Val, wires::TRANSFORM};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const GUN: &str = "abilities/gunslinger/revamp";
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    // A hundredth of the damage dealt, so that a fae lives through the full charge to show the
    // weakness its explosion leaves.
    let mut base = BaseStats::of(trove_world::data::Data::builtin());
    base.0[trove_world::combat::OUTGOING_DAMAGE] = 0.01;
    let players = PlayerBuilder::load(&install, base)
        .expect("the classes load")
        .with_world(&content);
    let gunslinger = 1;
    let harness = Harness::start_with(Options {
        content: Some(std::sync::Arc::new(
            troved::HubEntry::synthetic_with(players, Some(gunslinger)).unwrap(),
        )),
        mobs: Some(std::sync::Arc::new(MobCatalog::of(
            &content.prefabs,
            &content.data,
        ))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, account, true).await;
    let owner = AccountRef::Id(AccountId(account));
    let level = Request::LevelSet(LevelSetParams {
        account: owner.clone(),
        level: 3,
        class: None,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    let class = ClassName::new("gunslinger").unwrap();
    act(&harness, puppet.id, PuppetAction::Class { class }).await;
    // A plain pistol, which the charged shot wants.
    let prefab = PrefabPath::new("equipment/adventure/weapon_pistol_clubits_01").unwrap();
    let grant = Request::GearGrant(GearGrantParams {
        account: owner,
        prefab: Some(prefab.clone()),
        item_type: None,
        rarity: Some(0),
        level: Some(0),
        stats: Vec::new(),
        style: None,
        unchecked: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
    let equipped = act(&harness, puppet.id, PuppetAction::Equip { prefab }).await;
    assert_eq!(equipped.note.as_deref(), Some("equipped"));
    let [x, y, z] = status(&harness, puppet.id).await.position;
    let away = PuppetAction::Teleport { x: x + 24.0, y, z };
    act(&harness, puppet.id, away).await;
    let spawned = |log: &[RawMessage], name: &str| {
        let mut spawns = log.iter().filter_map(reading::parse_object_spawn);
        spawns.any(|shown| shown.asset_path.is_some_and(|path| path.ends_with(name)))
    };
    let told_after = async |before: u64| {
        let deadline = std::time::Instant::now() + TIMEOUT;
        while energy_told(&harness, puppet.id).await == before {
            assert!(std::time::Instant::now() < deadline, "no energy told");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };

    // Right mouse held to a full charge: the full tier's bullet at 150, its explosion and the
    // weakness it leaves on the fae, and the slow fall alone on the puppet in map 0, a hit's.
    let gun = |name: &str| format!("{GUN}/{name}");
    let (fall, steady) = (
        gun("basic_shoot_bullet_effect_slowfall"),
        gun("basic_shoot_stability"),
    );
    let weakness = gun("charge_shot_damage_multiplier_effect");
    let fae = mob_beside(&harness, puppet.id).await;
    let before = energy_told(&harness, puppet.id).await;
    dealt_on(&harness, puppet.id, &gun("charge_shot"), &fae).await;
    let log = until_all(&mut player.world, |log| {
        spawned(log, "charge_shot_fullcharge_explosion")
            && added_to(log, fae.entity, 0, &weakness).is_some()
            && added_to(log, puppet.entity, 0, &fall).is_some()
    })
    .await;
    let steadied = |map| added_to(&log, puppet.entity, map, &steady).is_some();
    assert!(!steadied(0) && !steadied(1));
    // The fae, which lives, goes, so that it does not fight the puppet.
    act(&harness, puppet.id, PuppetAction::Despawn).await;
    let speed = log.iter().find_map(|m| {
        (m.type_id == wire::WorldSpawnEntity::TYPE_ID).then_some(())?;
        let spawn = wire::WorldSpawnEntity::from_raw(m).ok()?;
        (spawn.asset_path?.ends_with("charge_shot_fullcharge_bullet")).then_some(())?;
        let view = UpdateView::parse_lenient(&spawn.entity).ok()?;
        let Val::Floats(velocity) = view.component(TRANSFORM)?.field(1)? else {
            return None;
        };
        Some(velocity.iter().map(|v| v * v).sum::<f32>().sqrt())
    });
    let full = |speed: f32| (speed - 150.0).abs() < 0.01;
    assert!(speed.is_some_and(full), "{speed:?}");
    told_after(before).await;

    // Three basic shots that hit, once that slow fall is gone: the slow fall and +100 Stability
    // on the puppet in map 1, an applier's.
    tokio::time::sleep(Duration::from_millis(3_500)).await;
    for _ in 0..3 {
        let fae = mob_beside(&harness, puppet.id).await;
        dealt_on(&harness, puppet.id, &gun("basic_shoot"), &fae).await;
    }
    let shot = until_all(&mut player.world, |log| {
        added_to(log, puppet.entity, 1, &fall).is_some()
            && added_to(log, puppet.entity, 1, &steady).is_some()
    })
    .await;
    let shot_fall_id = added_to(&shot, puppet.entity, 1, &fall).unwrap();
    act(&harness, puppet.id, PuppetAction::Despawn).await;

    // Blast Jump: its pair on the puppet, then the explosion below it.
    let before = energy_told(&harness, puppet.id).await;
    let path = Some(PrefabPath::new(gun("blast_jump")).unwrap());
    let jump = PuppetAction::Ability { path, aim: None };
    act(&harness, puppet.id, jump).await;
    let slow = gun("blast_jump_effect_slowfall");
    let steady = gun("blast_jump_stability");
    let log = until_all(&mut player.world, |log| {
        added_to(log, puppet.entity, 1, &slow).is_some()
            && added_to(log, puppet.entity, 1, &steady).is_some()
            && spawned(log, "blast_jump_explosion")
    })
    .await;
    told_after(before).await;

    // A dodge: both slow falls off at once, their 3.25 s far off, and the Stability kept.
    let fall_id = added_to(&log, puppet.entity, 1, &slow).unwrap();
    let steady_id = added_to(&log, puppet.entity, 1, &steady).unwrap();
    let path = Some(PrefabPath::new("ability_dodge").unwrap());
    let dodge = PuppetAction::Ability { path, aim: None };
    let dodged = std::time::Instant::now();
    act(&harness, puppet.id, dodge).await;
    let gone = |log: &[RawMessage], id| removed_from(log, puppet.entity, 1, id);
    let log = until_all(&mut player.world, |log| {
        gone(log, fall_id) && gone(log, shot_fall_id)
    })
    .await;
    assert!(dodged.elapsed() < Duration::from_millis(1_500));
    assert!(!gone(&log, steady_id));
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_dracolyte`. A level 5 puppet of the install's Dracolyte, listed since step DR11, with
/// a plain staff, dealing a thousandth so that a fae lives through each use, away from the
/// watcher, shows the dragon in form A on its shoulder. Its flame held 1.1 s on a fae hits 4
/// times, fills Dragonpower to 4 and slows it ×0.6 while held; Spit Fire then empties the pool and
/// fires the fireball, which explodes. Burnt Offering's idol, flamed, explodes after the flame's
/// second tick, where its fuse would take 2 s, and the throw tells it its energy. Avatar of Flame
/// tells its dragon form, the same hold in it hits 5 times, and the class's set comes back about
/// 15 s on. A switch to the ice mage takes the dragon and the switch back brings a new one, each
/// before the class is told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_dracolyte_flames_spits_fire_sets_off_its_idol_and_becomes_the_dragon() {
    use trove_admin::{GearGrantParams, LevelSetParams, PrefabPath};
    use trove_entity::wires::{STATS, TAGS, TEAM, TRANSFORM};
    use trove_entity::{Change, UpdateView, Val};
    use trove_world::stats::op::MULTIPLY;
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    use troved::world::net_event::{BEGIN_INTERACTION, END_INTERACTION};
    const DRACO: &str = "abilities/dracolyte";
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut base = BaseStats::of(trove_world::data::Data::builtin());
    base.0[trove_world::combat::OUTGOING_DAMAGE] = 0.001;
    let players = PlayerBuilder::load(&install, base)
        .expect("the classes load")
        .with_world(&content);
    let (dracolyte, ice_mage) = (3, 6);
    let harness = Harness::start_with(Options {
        content: Some(std::sync::Arc::new(
            troved::HubEntry::synthetic_with(players, Some(dracolyte)).unwrap(),
        )),
        mobs: Some(std::sync::Arc::new(MobCatalog::of(
            &content.prefabs,
            &content.data,
        ))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, account, true).await;
    let me = puppet.entity;
    let spawned = |m: &RawMessage, name: &str| {
        let shown = reading::parse_object_spawn(m)?;
        (shown.asset_path?.ends_with(name)).then_some(shown.entity)
    };
    // Its dragon, whose 0x0C names it, not the watcher's, a Dracolyte too, in form A: its place,
    // its rig and parts, its owner and its tags.
    let its_dragon = |m: &RawMessage| {
        let dragon = spawned(m, "dragon_familiar_npc")?;
        let spawn = wire::WorldSpawnEntity::from_raw(m).ok()?;
        let view = UpdateView::parse_lenient(&spawn.entity).ok()?;
        let owner = view.component(TEAM)?.field(0)?;
        matches!(owner, Val::I64(owner) | Val::Int(owner) if owner as u64 == me).then_some(())?;
        let wires: Vec<u64> = view.wires().collect();
        assert_eq!(wires, [TRANSFORM, 0x50, 0x178, TEAM, TAGS]);
        Some(dragon)
    };
    let class_told =
        |class: i64| move |m: &RawMessage| reading::parse_class_update(m) == Some((me, class));
    let switch = async |class: &str| {
        let class = ClassName::new(class).unwrap();
        act(&harness, puppet.id, PuppetAction::Class { class }).await;
    };
    let owner = AccountRef::Id(AccountId(account));
    let level = Request::LevelSet(LevelSetParams {
        account: owner.clone(),
        level: 5,
        class: None,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    switch("dracolyte").await;
    // The dragon on its shoulder, shown with it.
    let (_, dragon) = until_found(&mut player.world, its_dragon).await;
    // A plain staff: the flame wants a weapon.
    let prefab = PrefabPath::new("equipment/adventure/weapon_staff_clubits_01").unwrap();
    let grant = Request::GearGrant(GearGrantParams {
        account: owner,
        prefab: Some(prefab.clone()),
        item_type: None,
        rarity: Some(0),
        level: Some(0),
        stats: Vec::new(),
        style: None,
        unchecked: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
    let equipped = act(&harness, puppet.id, PuppetAction::Equip { prefab }).await;
    assert_eq!(equipped.note.as_deref(), Some("equipped"));
    let [x, y, z] = status(&harness, puppet.id).await.position;
    act(
        &harness,
        puppet.id,
        PuppetAction::Teleport { x: x + 24.0, y, z },
    )
    .await;

    let event = |m: &RawMessage| {
        let is_event = m.type_id == wire::WorldNetEvent::TYPE_ID;
        is_event
            .then(|| server_event(m))
            .filter(|(who, ..)| *who == me)
    };
    let named = |name: &'static str| move |m: &RawMessage| event(m).is_some_and(|e| e.1 == name);
    let power = |m: &RawMessage| match event(m)?.2.as_slice() {
        [Param::Uint(1), Param::F32(old), Param::F32(new)] => Some((*old, *new)),
        _ => None,
    };
    // Its modifiers' changes: the ids added with (stat, operation, amount), and those removed.
    let modifiers = |m: &RawMessage| {
        let update = wire::WorldEntityUpdate::from_raw(m).ok()?;
        (update.entity_or_container_id as u64 == me).then_some(())?;
        let view = UpdateView::parse_lenient(&update.state).ok()?;
        let patch = view.component(STATS)?.patch(0, 1)?;
        let added = patch.entries.iter().filter_map(|(id, change)| {
            let Change::Replace(Val::Obj(modifier)) = change else {
                return None;
            };
            match (modifier.get(0, 0), modifier.get(0, 1), modifier.get(0, 2)) {
                (Some(Val::Int(stat)), Some(Val::Int(op)), Some(Val::F32(amount))) => {
                    Some((*id, (*stat, *op, *amount)))
                }
                _ => None,
            }
        });
        Some((added.collect::<Vec<_>>(), patch.removed.clone()))
    };
    let stats = |m: &RawMessage| modifiers(m).is_some();
    let at = |log: &[RawMessage], found: &dyn Fn(&RawMessage) -> bool| log.iter().position(found);
    let path = |name: &str| Some(PrefabPath::new(format!("{DRACO}/{name}")).unwrap());
    let flame = PuppetAction::Ability {
        path: path("basic_attack"),
        aim: None,
    };
    // One hold of the flame: its messages up to its end, and its hits.
    let hold = async |world: &mut Client| {
        let before = status(&harness, puppet.id).await.hits_dealt;
        act(&harness, puppet.id, flame.clone()).await;
        let log = until_all(world, |log| {
            at(log, &named(BEGIN_INTERACTION)) < at(log, &named(END_INTERACTION))
        })
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let hits = status(&harness, puppet.id).await.hits_dealt - before;
        (log, hits)
    };

    // The flame: 4 hits in its hold, Dragonpower 1 a hit, the slow on at its begin and off after.
    let fae = mob_beside(&harness, puppet.id).await;
    let (log, hits) = hold(&mut player.world).await;
    assert_eq!(hits, 4);
    let log = [
        log,
        until_all(&mut player.world, |log| log.iter().any(stats)).await,
    ]
    .concat();
    let (begun, filled) = (
        at(&log, &named(BEGIN_INTERACTION)),
        at(&log, &|m| power(m).is_some()),
    );
    let changes: Vec<(f32, f32)> = log.iter().filter_map(power).collect();
    assert_eq!(changes.last().map(|change| change.1), Some(4.0));
    // The slow, a ×0.6 of the move speed (stat 8), added and then removed.
    let slowed = log.iter().enumerate().find_map(|(i, m)| {
        let (added, _) = modifiers(m)?;
        let slow = added
            .iter()
            .find(|(_, modifier)| *modifier == (8, MULTIPLY, 0.6));
        slow.map(|(id, _)| (i, *id))
    });
    let (on, slow) = slowed.expect("the slow on");
    assert!(
        Some(on) > begun && Some(on) < filled,
        "the slow on in its hold"
    );
    let last_fill = log.iter().rposition(|m| power(m).is_some());
    let off = log
        .iter()
        .rposition(|m| modifiers(m).is_some_and(|(_, gone)| gone.contains(&slow)));
    assert!(off > last_fill, "the slow off");

    // Spit Fire at 4: the pool emptied before the fireball, and its explosion.
    let [fx, fy, fz] = fae.position;
    let spit = PuppetAction::Ability {
        path: path("dragon"),
        aim: Some([fx, fy + 1.0, fz]),
    };
    act(&harness, puppet.id, spit).await;
    let log = until_all(&mut player.world, |log| {
        log.iter()
            .any(|m| spawned(m, "dragon_effect_explosion_2").is_some())
    })
    .await;
    let emptied = at(&log, &|m| power(m) == Some((4.0, 0.0)));
    let fired = at(&log, &|m| spawned(m, "dragon_effect_shot_2").is_some());
    assert!(
        emptied.is_some() && emptied < fired,
        "{emptied:?} {fired:?}"
    );
    act(&harness, puppet.id, PuppetAction::Despawn).await;

    // Burnt Offering by a fae, then the flame: the idol explodes within the flame's hold.
    let fae = mob_beside(&harness, puppet.id).await;
    let energy = energy_told(&harness, puppet.id).await;
    let throw = PuppetAction::Ability {
        path: path("idol_bomb"),
        aim: Some(fae.position),
    };
    act(&harness, puppet.id, throw).await;
    until_found(&mut player.world, |m| spawned(m, "idol_bomb_effect_idol")).await;
    let (log, _) = hold(&mut player.world).await;
    let blast = at(&log, &|m| {
        spawned(m, "idol_bomb_effect_explosion").is_some()
    });
    // Two flame ticks, at 0.2 and 0.45 s, each tell the fae's and the idol's Dragonpower; the
    // blast comes before the third.
    let fills: Vec<usize> = (0..log.len())
        .filter(|&i| power(&log[i]).is_some())
        .collect();
    assert!(at(&log, &named(BEGIN_INTERACTION)) < blast);
    assert!(
        fills.len() > 4 && Some(fills[3]) < blast && blast < Some(fills[4]),
        "{fills:?} {blast:?}"
    );
    assert!(
        energy_told(&harness, puppet.id).await > energy,
        "the throw's energy told"
    );
    act(&harness, puppet.id, PuppetAction::Despawn).await;

    // Avatar of Flame: the dragon's set told, 5 hits in the same hold, the class's set at 15 s.
    let set = |m: &RawMessage| {
        let update = wire::WorldEntityUpdate::from_raw(m).ok()?;
        (update.entity_or_container_id as u64 == me).then_some(())?;
        let view = UpdateView::parse_lenient(&update.state).ok()?;
        match view.component(0x52)?.field(0)? {
            Val::Str(set) => Some(set),
            _ => None,
        }
    };
    let avatar = PuppetAction::Ability {
        path: path("dragonman"),
        aim: None,
    };
    act(&harness, puppet.id, avatar).await;
    let (_, formed) = until_found(&mut player.world, set).await;
    let became = std::time::Instant::now();
    assert!(formed.contains("dracolyte_ultimate"), "{formed}");
    mob_beside(&harness, puppet.id).await;
    let (_, hits) = hold(&mut player.world).await;
    assert_eq!(hits, 5);
    act(&harness, puppet.id, PuppetAction::Despawn).await;
    let (_, back) = until_found(&mut player.world, set).await;
    assert!(!back.contains("ultimate"), "{back}");
    assert!(became.elapsed() > Duration::from_secs(14));

    // A switch away takes the dragon and the switch back brings it, each before the class is
    // told.
    let familiar = |log: &[RawMessage]| log.iter().find_map(its_dragon);
    switch("icemage").await;
    let (left, ()) =
        until_found(&mut player.world, |m| class_told(ice_mage)(m).then_some(())).await;
    switch("dracolyte").await;
    let (back, ()) = until_found(&mut player.world, |m| {
        class_told(dracolyte)(m).then_some(())
    })
    .await;
    assert!(familiar(&left).is_none() && familiar(&back).is_some());
    assert!(
        left.iter()
            .any(|m| reading::parse_object_despawn(m) == Some(dragon))
    );
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_knight`. A level 5 puppet of the install's knight, the starter class listed since
/// step KN9, with a plain sword dealing a thousandth, so that a fae lives through each hit, away
/// from the watcher, a knight too; a second puppet is its friend. Three swings leave the
/// Retribution debuff on a fae. The faes' hits fill the pool to its third glow, and one swing
/// spends it. Smash turns a fae from the friend to the knight; Iron Will heals the knight to full
/// and shields both, the friend holding the share; Charge! hits two faes and leaves each stunned
/// and taunted. Smash and Charge! tell their owner its energy; the route check
/// (`world/actions.rs`) pins their 20 and 40. The class gem's horse shot is not played, a puppet
/// socketing no gem, but its swing is the one the swaps add, read 1/6 s in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_knight_debuffs_glows_spends_taunts_shields_and_charges() {
    use trove_admin::{GearGrantParams, LevelSetParams, PrefabPath};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const KNIGHT: &str = "abilities/knight";
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut base = BaseStats::of(trove_world::data::Data::builtin());
    base.0[trove_world::combat::OUTGOING_DAMAGE] = 0.001;
    let loaded = PlayerBuilder::load(&install, base).expect("the classes load");
    let loaded = loaded.with_world(&content);
    let players = (loaded.clone()).with_swapped_swings(&install, &content.abilities);
    // What swaps put on the listed bars adds the horse shot's swing, hitting 1/6 s into its
    // animation (D17), the Bard's gem swings (step BD7), the Lunar Lancer's Crescent Combo
    // (lunarlancer step LL10), the Vanguardian's Eyebeam (crimefighter step CF6), Aegis
    // Assault's Bash (spirittank step RV7) and the Candy Barbarian's prestige spin, which no ring
    // troved wears swaps in (candybarbarian step CB5); every other ability swings as before.
    let hits = |players: &PlayerBuilder, path: &str| {
        let (source, set) = players.swing_set(path)?;
        let variants = set.variants.iter();
        let hits = variants.map(|v| v.hits.iter().map(|hit| hit.0).collect::<Vec<_>>());
        Some((source, hits.collect::<Vec<_>>()))
    };
    let moved: Vec<&str> = (content.abilities.iter())
        .map(|ability| ability.path.as_str())
        .filter(|path| hits(&loaded, path) != hits(&players, path))
        .collect();
    let swapped = ["01", "02", "03"].map(|n| format!("abilities/bard/basic_attack_gem_{n}"));
    let combo = "abilities/lunarlancer/revamp/two_hit_combo_transformed".to_owned();
    let eyebeam = "abilities/crimefighter/eye_beam_ranged".to_owned();
    eprintln!("Eyebeam's swing {:?}", hits(&players, &eyebeam));
    let aegis = "abilities/spirittank/active_smash_dot".to_owned();
    eprintln!("Aegis Assault's swing {:?}", hits(&players, &aegis));
    let horse = format!("{KNIGHT}/horse_shot");
    let spin = "abilities/mods_01/candybarbarian/spin_to_win_swirlwind".to_owned();
    let swapped = [&swapped[..], &[eyebeam, horse, combo, spin, aegis]].concat();
    assert_eq!(moved, swapped);
    let horse = hits(&players, &format!("{KNIGHT}/horse_shot")).map(|(_, hits)| hits.concat());
    let read = |at: f32| (at - 1.0 / 6.0).abs() < 1e-3;
    assert!(
        matches!(horse.as_deref(), Some(&[at]) if read(at)),
        "{horse:?}"
    );
    let harness = Harness::start_with(Options {
        content: Some(std::sync::Arc::new(
            troved::HubEntry::synthetic_with(players, Some(0)).unwrap(),
        )),
        mobs: Some(std::sync::Arc::new(MobCatalog::of(
            &content.prefabs,
            &content.data,
        ))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let friend_account = harness.allow_and_skip(FRIEND_ACCOUNT, "Friend").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let (puppet, friend) = (
        add(&harness, account, true).await,
        add(&harness, friend_account, true).await,
    );
    let (me, mate) = (puppet.entity, friend.entity);
    let owner = AccountRef::Id(AccountId(account));
    let level = Request::LevelSet(LevelSetParams {
        account: owner.clone(),
        level: 5,
        class: None,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    // Its bar and its maximum health as the switch builds them, at its level.
    let class = ClassName::new("knight").unwrap();
    act(&harness, puppet.id, PuppetAction::Class { class }).await;
    let prefab = PrefabPath::new("equipment/adventure/weapon_1h_sword_clubits_01").unwrap();
    let grant = Request::GearGrant(GearGrantParams {
        account: owner,
        prefab: Some(prefab.clone()),
        item_type: None,
        rarity: Some(0),
        level: Some(0),
        stats: Vec::new(),
        style: None,
        unchecked: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
    let equipped = act(&harness, puppet.id, PuppetAction::Equip { prefab }).await;
    assert_eq!(equipped.note.as_deref(), Some("equipped"));
    let [x, y, z] = status(&harness, puppet.id).await.position;
    let teleport = |x, z| PuppetAction::Teleport { x, y, z };
    act(&harness, puppet.id, teleport(x + 24.0, z)).await;
    act(&harness, friend.id, teleport(x + 24.0, z + 40.0)).await;
    let ability = |name: &str, aim: Option<[f32; 3]>| PuppetAction::Ability {
        path: Some(PrefabPath::new(format!("{KNIGHT}/{name}")).unwrap()),
        aim,
    };
    let holds = |log: &[RawMessage], holder: u64, name: &str| {
        let path = format!("{KNIGHT}/{name}");
        (0..3).find_map(|map| Some((map, added_to(log, holder, map, &path)?)))
    };
    let swing = format!("{KNIGHT}/basic_melee");

    // Three swings at a fae: it holds the debuff.
    let fae = mob_beside(&harness, puppet.id).await;
    for _ in 0..3 {
        dealt_on(&harness, puppet.id, &swing, &fae).await;
    }
    let debuffed = |m: &RawMessage| {
        holds(
            std::slice::from_ref(m),
            fae.entity,
            "passive_target_debuff_mod",
        )
    };
    until_found(&mut player.world, debuffed).await;

    // The faes' hits, a second apart at least, light the third glow; one swing that lands puts the
    // pool to 0 and the glow out.
    mob_beside(&harness, puppet.id).await;
    let glow = |m: &RawMessage| holds(std::slice::from_ref(m), me, "basic_melee_damage_override_3");
    let (_, (map, glow)) = until_found(&mut player.world, glow).await;
    let fae = mob_beside(&harness, puppet.id).await;
    dealt_on(&harness, puppet.id, &swing, &fae).await;
    let emptied = |m: &RawMessage| {
        if m.type_id != wire::WorldNetEvent::TYPE_ID {
            return false;
        }
        let (who, event, params) = server_event(m);
        let to_0 = matches!(params[..], [Param::Uint(4), _, Param::F32(new)] if new == 0.0);
        who == me && event == "OnFuelChanged" && to_0
    };
    until_all(&mut player.world, |log| {
        log.iter().any(emptied) && removed_from(log, me, map, glow)
    })
    .await;
    act(&harness, puppet.id, PuppetAction::Despawn).await;

    // Smash beside a fae that chases the friend: it turns to the knight.
    let chaser = mob_beside(&harness, friend.id).await.entity;
    until_found(&mut player.world, |m| {
        chase(m).filter(|it| *it == (chaser, mate))
    })
    .await;
    let seen = status(&harness, friend.id).await.mobs;
    let seen = seen
        .iter()
        .find(|mob| mob.entity == chaser)
        .expect("the chaser seen");
    let [cx, cy, cz] = seen.position;
    let near = PuppetAction::Teleport {
        x: cx + 1.0,
        y: cy,
        z: cz,
    };
    act(&harness, puppet.id, near).await;
    act(
        &harness,
        puppet.id,
        PuppetAction::Face { yaw_degrees: -90.0 },
    )
    .await;
    let energy = energy_told(&harness, puppet.id).await;
    act(&harness, puppet.id, ability("smash", None)).await;
    until_found(&mut player.world, |m| {
        chase(m).filter(|it| *it == (chaser, me))
    })
    .await;
    assert!(
        energy_told(&harness, puppet.id).await > energy,
        "Smash's energy told"
    );

    // Iron Will, the knight hurt and the friend near: the knight healed to full, both shielded,
    // the friend holding the share.
    let health = async || {
        status(&harness, puppet.id)
            .await
            .health_percent
            .unwrap_or(0.0)
    };
    let deadline = std::time::Instant::now() + TIMEOUT;
    while health().await >= 100.0 {
        assert!(std::time::Instant::now() < deadline, "the knight not hurt");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    act(&harness, puppet.id, ability("shield_heal", None)).await;
    until_all(&mut player.world, |log| {
        holds(log, me, "shield_heal_effect_shield").is_some()
            && holds(log, mate, "shield_heal_redirect_effect").is_some()
            && holds(log, mate, "shield_heal_redirect_effect_shield").is_some()
    })
    .await;
    // Polled a little, as the puppet reads its own frames apart from the watcher's: regen gives
    // back 1 % a second, too slow to fake the heal.
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    loop {
        let healed = health().await;
        if (healed - 100.0).abs() < 0.01 {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{healed} %");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    act(&harness, puppet.id, PuppetAction::Despawn).await;

    // Charge! through two faes by the knight: each stunned and taunted.
    let fae = trove_admin::MobName::new("fae").unwrap();
    act(
        &harness,
        puppet.id,
        PuppetAction::Spawn { mob: fae, count: 2 },
    )
    .await;
    let deadline = std::time::Instant::now() + TIMEOUT;
    let (at, faes) = loop {
        let now = status(&harness, puppet.id).await;
        let near: Vec<_> = (now.mobs.iter())
            .filter(|mob| !mob.dying && mob.distance <= 2.5)
            .collect();
        if let [a, b] = near[..] {
            break (now.position, [a.clone(), b.clone()]);
        }
        assert!(std::time::Instant::now() < deadline, "no two faes came");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    // Through their middle and 3 blocks on, at its feet's height.
    let [ax, ay, az] = at;
    let middle = |k: usize| (faes[0].position[k] + faes[1].position[k]) / 2.0;
    let (dx, dz) = (middle(0) - ax, middle(2) - az);
    let on = 1.0 + 3.0 / dx.hypot(dz).max(0.1);
    let aim = [ax + dx * on, ay, az + dz * on];
    let energy = energy_told(&harness, puppet.id).await;
    act(&harness, puppet.id, ability("charge", Some(aim))).await;
    until_all(&mut player.world, |log| {
        (faes.iter()).all(|fae| {
            ["smash_stun", "smash_taunt"]
                .iter()
                .all(|name| holds(log, fae.entity, name).is_some())
        })
    })
    .await;
    assert!(
        energy_told(&harness, puppet.id).await > energy,
        "the charge's energy told"
    );
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_tomb_raiser`. A level 5 puppet of the install's Tomb Raiser, listed since step TR12,
/// with a plain staff, away from the watcher in the hub, whose world type denies the passive's
/// skeleton. Its passive tells a soul and brings no skeleton; Banshee's Boon swaps the beam for
/// the ghost beam, whose leech goes on the puppet, and ends when the drain empties its energy; the
/// beam leeches on a fae. At 3 souls a right-click brings 3 skeletons and empties the souls; at 3
/// again it brings 3 more and possesses the 3 that stood; Grave Goliath's golem then takes their possessions
/// into its fuel 4. Its energy comes back fast (base EnergyRegen 1,000), so that the golem need
/// not wait. The class gem's banshee is not played, a puppet socketing no gem.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_tomb_raiser_haunts_leeches_summons_possesses_and_brings_the_golem() {
    use trove_admin::{GearGrantParams, LevelSetParams, PrefabPath};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const TOMB: &str = "abilities/tombraiser";
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut base = BaseStats::of(trove_world::data::Data::builtin());
    base.0[trove_world::stats::ENERGY_REGEN] = 1_000.0;
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let tomb_raiser = 10;
    let harness = Harness::start_with(Options {
        content: Some(std::sync::Arc::new(
            troved::HubEntry::synthetic_with(players.with_world(&content), Some(tomb_raiser))
                .unwrap(),
        )),
        mobs: Some(std::sync::Arc::new(MobCatalog::of(
            &content.prefabs,
            &content.data,
        ))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, account, true).await;
    let me = puppet.entity;
    let owner = AccountRef::Id(AccountId(account));
    let level = Request::LevelSet(LevelSetParams {
        account: owner.clone(),
        level: 5,
        class: None,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    let class = ClassName::new("tombraiser").unwrap();
    act(&harness, puppet.id, PuppetAction::Class { class }).await;
    let prefab = PrefabPath::new("equipment/adventure/weapon_staff_clubits_01").unwrap();
    let grant = Request::GearGrant(GearGrantParams {
        account: owner,
        prefab: Some(prefab.clone()),
        item_type: None,
        rarity: Some(0),
        level: Some(0),
        stats: Vec::new(),
        style: None,
        unchecked: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
    let equipped = act(&harness, puppet.id, PuppetAction::Equip { prefab }).await;
    assert_eq!(equipped.note.as_deref(), Some("equipped"));
    let [x, y, z] = status(&harness, puppet.id).await.position;
    let away = PuppetAction::Teleport { x: x + 24.0, y, z };
    act(&harness, puppet.id, away).await;
    let ability = |name: &str| PuppetAction::Ability {
        path: Some(PrefabPath::new(format!("{TOMB}/{name}")).unwrap()),
        aim: None,
    };
    let holds = |log: &[RawMessage], holder: u64, name: &str| {
        let path = format!("{TOMB}/{name}");
        (0..3).find_map(|map| Some((map, added_to(log, holder, map, &path)?)))
    };
    // The new amount of a change of `who`'s fuel `kind`, told to the watcher.
    let fuel = |m: &RawMessage, who: u64, kind: u64| {
        (m.type_id == wire::WorldNetEvent::TYPE_ID).then_some(())?;
        match server_event(m) {
            (at, event, params) if at == who && event == "OnFuelChanged" => match params[..] {
                [Param::Uint(k), _, Param::F32(new)] if k == kind => Some(new),
                _ => None,
            },
            _ => None,
        }
    };
    let souls = |m: &RawMessage| fuel(m, me, 6);
    let born = |log: &[RawMessage], name: &str| -> Vec<u64> {
        let shown = log.iter().filter_map(reading::parse_object_spawn);
        let shown =
            shown.filter(|shown| shown.asset_path.as_ref().is_some_and(|p| p.ends_with(name)));
        shown.map(|shown| shown.entity).collect()
    };
    let skeletons = |log: &[RawMessage]| born(log, "throw_minion_effect_minion");
    // The watcher's messages until `souls` reach `n` `within` its time: the passive's ticks every
    // 10 s and the deaths of the faes about the puppet.
    let until_souls = async |world: &mut Client, n: f32, within: Duration| {
        let (deadline, mut log) = (std::time::Instant::now() + within, Vec::new());
        while !log.iter().any(|m| souls(m) == Some(n)) {
            assert!(std::time::Instant::now() < deadline, "no {n} souls in time");
            match world.read(Duration::from_secs(1)).await {
                Some(Read::Message(message)) => log.push(message),
                Some(Read::Closed) => panic!("the server closed the connection"),
                None => {}
            }
        }
        log
    };

    // The passive's first soul, and no skeleton in the hub.
    let mut seen = until_souls(&mut player.world, 1.0, TIMEOUT * 6).await;
    // Banshee's Boon at full energy, then the beam on a fae: the ghost beam's leech on the puppet,
    // and the form gone once the drain empties the energy.
    mob_beside(&harness, puppet.id).await;
    act(&harness, puppet.id, ability("ghost_form")).await;
    act(&harness, puppet.id, ability("basic_attack")).await;
    let log = until_all(&mut player.world, |log| {
        holds(log, me, "ghost_form_effect_spawn").is_some()
            && holds(log, me, "basic_attack_ghost_effect_leech").is_some()
    })
    .await;
    let (map, form) = holds(&log, me, "ghost_form_effect_spawn").unwrap();
    seen.extend(log);
    let log = until_all(&mut player.world, |log| removed_from(log, me, map, form)).await;
    seen.extend(log);
    // The beam, now the normal one: its hits and its leech.
    let fae = mob_beside(&harness, puppet.id).await;
    let before = status(&harness, puppet.id).await.hits_dealt;
    act(&harness, puppet.id, ability("basic_attack")).await;
    let log = until_all(&mut player.world, |log| {
        holds(log, me, "basic_attack_normal_effect_leech").is_some()
    })
    .await;
    seen.extend(log);
    assert!(
        status(&harness, puppet.id).await.hits_dealt > before,
        "{}",
        fae.entity
    );
    seen.extend(until_souls(&mut player.world, 3.0, TIMEOUT * 6).await);
    assert!(skeletons(&seen).is_empty(), "a skeleton in the hub");

    // Right mouse at 3 souls and no skeleton: 3 skeletons, the souls emptied.
    act(&harness, puppet.id, ability("primary_base")).await;
    let log = until_all(&mut player.world, |log| {
        skeletons(log).len() == 3 && log.iter().any(|m| souls(m) == Some(0.0))
    })
    .await;
    let first = skeletons(&log);
    // Faes for the skeletons, whose deaths about the puppet bring souls; at 3, right mouse again:
    // the recount finds the 3, 3 more come, and the possession takes the 3 that stood, the new
    // ones not (OBSERVED 1, hub 182.766). The 3 souls must come within 20 s, before the skeletons'
    // own drain ends them at about 30 s: the passive's ticks alone would take about 30 s.
    let fae = trove_admin::MobName::new("fae").unwrap();
    act(
        &harness,
        puppet.id,
        PuppetAction::Spawn { mob: fae, count: 3 },
    )
    .await;
    until_souls(&mut player.world, 3.0, Duration::from_secs(20)).await;
    act(&harness, puppet.id, ability("primary_base")).await;
    let possessed = |log: &[RawMessage]| -> Vec<u64> {
        let held = |at: &&u64| holds(log, **at, "frenzy_effect_buff_throw_minion").is_some();
        first.iter().filter(held).copied().collect()
    };
    let log = until_all(&mut player.world, |log| {
        skeletons(log).len() == 3 && possessed(log) == first
    })
    .await;
    let second = skeletons(&log);
    let new_possessed =
        (second.iter()).filter(|&&at| holds(&log, at, "frenzy_effect_buff_throw_minion").is_some());
    assert_eq!(new_possessed.count(), 0, "{second:?}");
    let possessed = possessed(&log).len() as f32;

    // Grave Goliath: its golem's fuel 4 reaches the possessed count.
    act(&harness, puppet.id, ability("ultimate_minion")).await;
    until_all(&mut player.world, |log| {
        let golem = born(log, "ultimate_minion_effect_minion");
        golem
            .first()
            .is_some_and(|&golem| log.iter().any(|m| fuel(m, golem, 4) == Some(possessed)))
    })
    .await;
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_solarion`. A level 5 puppet of the install's Solarion, listed since step SO14, its
/// class gem Prismatic Link socketed, away from the watcher in the hub, among faes its phoenix does
/// not kill, whose swings take a twentieth of a maximum. Its first volley flies one arrow. One
/// phoenix is born 4 s after the switch, however often the class and its level are set again, with
/// `noloot`, and follows; past 22 blocks it goes with no egg, and the next comes within 4.5 s.
/// Prismatic Blast at no energy ends at once, after the gem's first pulse, a blast at the phoenix
/// and one at the puppet. The faes kill the phoenix: an egg, which Guiding Light hatches into a new
/// phoenix with its blast, none coming meanwhile. They kill the puppet: its phoenix goes, and the
/// next comes about 7 s after the respawn. A switch 1 s after a Solar Flare ends its slow fall's
/// tail; what the switch leaves held is printed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_solarions_phoenix_follows_dies_to_an_egg_hatches_and_comes_back() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use trove_admin::{LevelSetParams, MobName, PrefabPath};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const SOL: &str = "abilities/solarion";
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut content = Arc::unwrap_or_clone(content);
    let mobs = include_str!("../../../data/mobs.yaml");
    let mobs = mobs.replace("  health: 1100 ", "  health: 1000000000 ");
    let tuning = include_str!("../../../data/tuning.yaml");
    let tuning = tuning.replace("mob_hit_share: 0.03 ", "mob_hit_share: 0.05 ");
    assert_ne!(
        mobs,
        include_str!("../../../data/mobs.yaml"),
        "the faes' health"
    );
    assert_ne!(
        tuning,
        include_str!("../../../data/tuning.yaml"),
        "the mobs' hit share"
    );
    let (biomes, traps) = (
        include_str!("../../../data/biomes.yaml"),
        include_str!("../../../data/traps.yaml"),
    );
    content.data = Arc::new(trove_world::data::Data::parse(&mobs, biomes, &tuning, traps).unwrap());
    let content = Arc::new(content);
    let base = BaseStats::of(trove_world::data::Data::builtin());
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    // The puppet's account, the class gem in the Solarion's first gem slot.
    let account = Arc::new(AtomicU64::new(0));
    let id_of = Arc::clone(&account);
    let prepare = move |store: &mut trove_store::Store| {
        let admin = trove_store::Actor::Admin { uid: 0, pid: 1 };
        let glyph = PUPPET_ACCOUNT.to_string();
        let id = store
            .accounts()
            .allow(admin, &glyph, Some("Played"))
            .unwrap()
            .id;
        store.import().skip(admin, id).unwrap();
        let gem = trove_store::ItemRow {
            container: trove_world::inventory::ContainerKind::Gems.index(),
            slot: 17 << 16,
            prefab: "item/gem/large/blue_solarion_swap_t110".into(),
            count: 1,
            data: None,
        };
        store.items().write(id, &[gem], &[]).unwrap();
        id_of.store(id.0 as u64, Ordering::SeqCst);
    };
    let knight = 0;
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(
            troved::HubEntry::synthetic_with(players.with_world(&content), Some(knight)).unwrap(),
        )),
        mobs: Some(Arc::new(MobCatalog::of(&content.prefabs, &content.data))),
        world_content: Some(content),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let account = account.load(Ordering::SeqCst);
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, account, true).await;
    let me = puppet.entity;
    let level_set = async || {
        let level = Request::LevelSet(LevelSetParams {
            account: AccountRef::Id(AccountId(account)),
            level: 5,
            class: Some(ClassName::new("solarion").unwrap()),
        });
        let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    };
    level_set().await;
    let teleport = |x, y, z| PuppetAction::Teleport { x, y, z };
    let [x, y, z] = status(&harness, puppet.id).await.position;
    act(&harness, puppet.id, teleport(x + 24.0, y, z)).await;
    let class = |name: &str| PuppetAction::Class {
        class: ClassName::new(name).unwrap(),
    };
    let ability = |name: &str, aim: Option<[f32; 3]>| PuppetAction::Ability {
        path: Some(PrefabPath::new(format!("{SOL}/{name}")).unwrap()),
        aim,
    };
    let fae = || PuppetAction::Spawn {
        mob: MobName::new("fae").unwrap(),
        count: 5,
    };
    // The spawns of `name` in `log`: each's id, place and whether it carries `noloot`.
    let spawns = |log: &[RawMessage], name: &str| -> Vec<(u64, [f32; 3], bool)> {
        let path = format!("{SOL}/{name}");
        let spawn = |m: &RawMessage| {
            let shown = reading::parse_object_spawn(m)?;
            (shown.asset_path.as_deref() == Some(path.as_str())).then_some(())?;
            let bytes = wire::WorldSpawnEntity::from_raw(m).ok()?.entity;
            let lootless = bytes.windows(6).any(|w| w == b"noloot");
            Some((shown.entity, shown.position?, lootless))
        };
        log.iter().filter_map(spawn).collect()
    };
    let phoenixes = |log: &[RawMessage]| spawns(log, "familiar_phoenix");
    let gone = |log: &[RawMessage], id: u64| {
        let position = wire::WorldEntityPosition::TYPE_ID;
        let at = |m: &RawMessage| m.field(0).and_then(|f| f.value.as_int());
        log.iter()
            .any(|m| m.type_id == position && at(m) == Some(i128::from(id)))
    };
    let apart =
        |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
    let holds = |log: &[RawMessage], name: &str| {
        let path = format!("{SOL}/{name}");
        (0..3).find_map(|map| Some((map, added_to(log, me, map, &path)?)))
    };
    let event = |m: &RawMessage, name: &str| {
        m.type_id == wire::WorldNetEvent::TYPE_ID
            && server_event(m).0 == me
            && server_event(m).1 == name
    };
    // The watcher's messages for `span`.
    let during = async |world: &mut Client, span: Duration| {
        let (end, mut log) = (std::time::Instant::now() + span, Vec::new());
        while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
            match world.read(left).await {
                Some(Read::Message(message)) => log.push(message),
                Some(Read::Closed) => panic!("the server closed the connection"),
                None => {}
            }
        }
        log
    };
    // The watcher's messages until `done` holds of them, within `within`.
    let until =
        async |world: &mut Client, within: Duration, done: &dyn Fn(&[RawMessage]) -> bool| {
            let (deadline, mut log) = (std::time::Instant::now() + within, Vec::new());
            while !done(&log) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "not seen in {within:?}"
                );
                match world.read(Duration::from_secs(1)).await {
                    Some(Read::Message(message)) => log.push(message),
                    Some(Read::Closed) => panic!("the server closed the connection"),
                    None => {}
                }
            }
            log
        };
    let mut seen = Vec::new();

    // The switch: a volley at radiance 0 flies one arrow, and one phoenix comes 4 s on (OBSERVED
    // 4.08 s), at the puppet, with `noloot`. The class and its level set again wear nothing anew.
    act(&harness, puppet.id, class("solarion")).await;
    let switched = std::time::Instant::now();
    act(&harness, puppet.id, ability("basic_attack", None)).await;
    act(&harness, puppet.id, class("solarion")).await;
    level_set().await;
    let mut log = until_all(&mut player.world, |log| !phoenixes(log).is_empty()).await;
    let born = switched.elapsed().as_secs_f32();
    log.extend(during(&mut player.world, Duration::from_millis(500)).await);
    let (phoenix, _, lootless) = phoenixes(&log)[0];
    assert!((3.5..=5.0).contains(&born) && lootless, "{born}");
    assert_eq!(phoenixes(&log).len(), 1);
    assert_eq!(spawns(&log, "basic_attack_bullet").len(), 1);
    // It follows its owner 6 blocks off, at its owner's speed.
    let [x, y, z] = status(&harness, puppet.id).await.position;
    act(&harness, puppet.id, PuppetAction::Goto { x: x + 6.0, y, z }).await;
    let follows = |m: &RawMessage| {
        let Ok(update) = wire::WorldEntityUpdate::from_raw(m) else {
            return false;
        };
        update.entity_or_container_id as u64 == phoenix
            && update.state.windows(15).any(|w| w == b"MatchOwnerSpeed")
    };
    until_all(&mut player.world, |log| log.iter().any(follows)).await;
    // Too far: it goes with no egg, and the next comes within 4.5 s.
    act(&harness, puppet.id, teleport(x + 36.0, y, z)).await;
    let mut log = until_all(&mut player.world, |log| gone(log, phoenix)).await;
    let removed = std::time::Instant::now();
    log.extend(until_all(&mut player.world, |log| !phoenixes(log).is_empty()).await);
    assert!(removed.elapsed() <= Duration::from_millis(4500));
    assert!(spawns(&log, "familiar_egg").is_empty());
    let phoenix = phoenixes(&log).last().unwrap().0;

    // Prismatic Blast with the gem at no energy, 4 blocks on from where the phoenix was born: the
    // spawner's 0x13C blasts at the puppet at its add, the gem's first pulse at the phoenix and at
    // the puppet, and the drain's first take ends both spawners at the next tick.
    act(
        &harness,
        puppet.id,
        PuppetAction::Goto { x: x + 40.0, y, z },
    )
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let here = status(&harness, puppet.id).await.position;
    act(&harness, puppet.id, ability("prismatic_burst_gem", None)).await;
    let log = until_all(&mut player.world, |log| {
        let held = holds(log, "prismatic_burst_effect_spawner");
        held.is_some_and(|(map, id)| removed_from(log, me, map, id))
    })
    .await;
    let blasts = spawns(&log, "prismatic_burst_explosion");
    let at_me = blasts
        .iter()
        .filter(|(_, at, _)| apart(*at, here) < 0.5)
        .count();
    // The 0x13C fires inside its add, before the end (gaps step G1), so its blast at the puppet
    // may come first: one is at the phoenix.
    assert_eq!((at_me, blasts.len()), (2, 3));
    assert!(
        blasts.iter().any(|(_, at, _)| apart(*at, here) >= 0.5),
        "the phoenix's"
    );
    seen.extend(log);

    // The faes kill the phoenix, the puppet out of their way: an egg, which Guiding Light hatches.
    act(&harness, puppet.id, fae()).await;
    act(&harness, puppet.id, teleport(here[0] + 12.0, y, z)).await;
    let laid = |log: &[RawMessage]| !spawns(log, "familiar_egg").is_empty() && gone(log, phoenix);
    let log = until(&mut player.world, TIMEOUT * 6, &laid).await;
    let (egg, laid, _) = spawns(&log, "familiar_egg")[0];
    assert_eq!(phoenixes(&log).len(), 0);
    act(&harness, puppet.id, PuppetAction::Despawn).await;
    act(
        &harness,
        puppet.id,
        teleport(laid[0] + 3.0, laid[1], laid[2]),
    )
    .await;
    act(&harness, puppet.id, ability("guiding_light", Some(laid))).await;
    let log = until_all(&mut player.world, |log| {
        gone(log, egg) && !phoenixes(log).is_empty()
    })
    .await;
    assert_eq!(phoenixes(&log).len(), 1);
    assert_eq!(
        spawns(&log, "familiar_egg_effect_fullhealth_explosion").len(),
        1
    );
    seen.extend(log);

    // The faes kill the puppet: its phoenix or egg goes with the death, within 0.25 s of it, and a
    // phoenix comes about 7 s after the respawn (the protection's 3 s, then the delay's 4 s).
    act(&harness, puppet.id, fae()).await;
    let died = |log: &[RawMessage]| log.iter().any(|m| event(m, "OnPlayerDeath"));
    let log = until(&mut player.world, TIMEOUT * 9, &died).await;
    let death = std::time::Instant::now();
    seen.extend(log);
    let alive = |log: &[RawMessage]| {
        let born = [phoenixes(log), spawns(log, "familiar_egg")].concat();
        born.into_iter().filter(|(id, ..)| !gone(log, *id)).count()
    };
    let within = death + Duration::from_millis(250);
    while alive(&seen) > 0 {
        let left = within.checked_duration_since(std::time::Instant::now());
        let read = match left {
            Some(left) => player.world.read(left).await,
            None => None,
        };
        let Some(Read::Message(message)) = read else {
            panic!("a phoenix or an egg outlives its owner by 0.25 s");
        };
        seen.push(message);
    }
    eprintln!("gone {:?} after the death", death.elapsed());
    act(&harness, puppet.id, PuppetAction::Despawn).await;
    let respawn = |log: &[RawMessage]| log.iter().any(|m| event(m, "OnPlayerResurrect"));
    let mut after = until_all(&mut player.world, respawn).await;
    let respawned = std::time::Instant::now();
    assert!(phoenixes(&after).is_empty());
    after.extend(
        until(&mut player.world, TIMEOUT, &|log| {
            !phoenixes(log).is_empty()
        })
        .await,
    );
    let back = respawned.elapsed().as_secs_f32();
    eprintln!("born {born} s after the switch, back {back} s after the respawn");
    assert!((6.5..=7.5).contains(&back), "{back}");

    // Solar Flare and, 1 s on, a switch: the slow fall's tail ends in the switch, which leaves
    // what is printed of what the puppet held.
    act(&harness, puppet.id, ability("solar_flare", None)).await;
    let tail = |log: &[RawMessage]| holds(log, "solar_wings_end_effect");
    after.extend(until_all(&mut player.world, |log| tail(log).is_some()).await);
    let (map, tail) = tail(&after).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let switched = std::time::Instant::now();
    act(&harness, puppet.id, class("knight")).await;
    after.extend(until_all(&mut player.world, |log| removed_from(log, me, map, tail)).await);
    // Its own end would come 3 s on.
    assert!(switched.elapsed() <= Duration::from_millis(500));
    let settled = std::time::Instant::now() + Duration::from_secs(1);
    while let Some(Read::Message(message)) = player.world.read(Duration::from_millis(100)).await {
        after.push(message);
        if std::time::Instant::now() > settled {
            break;
        }
    }
    let mut held = BTreeMap::new();
    for patch in (after.iter()).flat_map(|m| (0..3).filter_map(|map| effects_of(m, me, map))) {
        for (id, change) in patch.entries {
            if let trove_entity::Change::Replace(trove_entity::Val::Obj(entry)) = change
                && let Some(trove_entity::Val::Prefab { path, .. }) = entry.get(0, 0)
            {
                held.insert(id, path.clone());
            }
        }
        patch.removed.iter().for_each(|id| drop(held.remove(id)));
    }
    eprintln!(
        "held after the switch: {:?}",
        held.values().collect::<Vec<_>>()
    );
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_bard`. Two level 5 puppets of the install's Bard, listed since step BD7, with a fist
/// weapon, the second with the class gem Melody Master socketed, beside a fae that stands still,
/// with energy enough. The switch tells the Melody manager and the weapon conversion, nothing else
/// of the passive or the class's f30, and the swing then deals the weapon's damage as Spell. The
/// ultimate key at Melody 0 begins Epic Riff: Melody 1 and Bardsong. With Bardsong's windows made
/// the primary one alone, a Nimble Dance in each of two gives Melody 2, then 3, the second tier's
/// swap told, and the swing deals ×4.5 where it dealt ×2.5. A thrown crystal stands and puts
/// Crystal Pop on the bar; Crystal Pop kills it, its swap's end told, and Singing Crystal is back.
/// 4 blocks off the fae, the gem's swing, 6 long, hits it, and the plain one, 2 long, does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_bard_riffs_dances_to_melody_3_pops_its_crystal_and_reaches_with_the_gem() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use trove_admin::{GearGrantParams, LevelSetParams, MobName, PrefabPath, StatGiven, StatName};
    use trove_content::tables::{EffectDetail, Prefabs};
    use trove_entity::{Change, Val};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const BARD: &str = "abilities/bard";
    // A little past the switch's start of Epic Riff, a tier of the ultimate: its own 10 s (FACT
    // `FUN_1406dd9a0`).
    const SWITCHED: Duration = Duration::from_millis(10_500);
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut content = Arc::unwrap_or_clone(content);
    // Faes that neither die, move nor hurt much.
    let mobs = include_str!("../../../data/mobs.yaml");
    let mobs = mobs.replace("  health: 1100 ", "  health: 1000000000 ");
    let mobs = mobs.replace("    8: 68.0 ", "    8: 0.01 ");
    let tuning = include_str!("../../../data/tuning.yaml");
    let tuning = tuning.replace("mob_hit_share: 0.03 ", "mob_hit_share: 0.001 ");
    let tuning = tuning.replace("walk_speed: 2.04 ", "walk_speed: 0.0003 ");
    let (biomes, traps) = (
        include_str!("../../../data/biomes.yaml"),
        include_str!("../../../data/traps.yaml"),
    );
    content.data = Arc::new(trove_world::data::Data::parse(&mobs, biomes, &tuning, traps).unwrap());
    // Bardsong's windows, the primary one alone, so that no dice choose them.
    let selector = format!("{BARD}/bardsong_spawn_selector");
    let (missing, unreadable): (Vec<String>, Vec<String>) = (
        content.prefabs.missing().map(str::to_owned).collect(),
        content.prefabs.unreadable().map(str::to_owned).collect(),
    );
    let mut prefabs: Vec<_> = content.prefabs.iter().cloned().collect();
    let held = prefabs.iter_mut().find(|prefab| prefab.path == selector);
    let detail = held.and_then(|held| Some(&mut held.effect.as_mut()?.detail));
    let Some(EffectDetail::Random(windows)) = detail else {
        panic!("Bardsong's 0x226");
    };
    for (path, weight) in &mut windows.entries {
        *weight = if path.ends_with("_primary") { 1.0 } else { 0.0 };
    }
    content.prefabs = Prefabs::from_prefabs(prefabs)
        .with_missing(missing.iter().map(String::as_str))
        .with_unreadable(unreadable.iter().map(String::as_str));
    let content = Arc::new(content);
    // Energy enough for every use at once, and no critical hit, whose chance the class's levels
    // raise, to blur a swing's damage.
    let mut base = BaseStats::of(trove_world::data::Data::builtin());
    base.0[trove_world::stats::ENERGY_REGEN] = 5_000.0;
    base.0[trove_world::combat::CRITICAL_HIT_CHANCE] = -1_000.0;
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let players = (players.with_world(&content)).with_swapped_swings(&install, &content.abilities);
    // The second puppet's account, the class gem in the Bard's first gem slot.
    let gemmed = Arc::new(AtomicU64::new(0));
    let id_of = Arc::clone(&gemmed);
    let prepare = move |store: &mut trove_store::Store| {
        let admin = trove_store::Actor::Admin { uid: 0, pid: 1 };
        let glyph = FRIEND_ACCOUNT.to_string();
        let allowed = store.accounts().allow(admin, &glyph, Some("Gemmed"));
        let id = allowed.unwrap().id;
        store.import().skip(admin, id).unwrap();
        let gem = trove_store::ItemRow {
            container: trove_world::inventory::ContainerKind::Gems.index(),
            slot: 16 << 16,
            prefab: "item/gem/large/blue_bard_attackswap_t110".into(),
            count: 1,
            data: None,
        };
        store.items().write(id, &[gem], &[]).unwrap();
        id_of.store(id.0 as u64, Ordering::SeqCst);
    };
    let knight = 0;
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(
            troved::HubEntry::synthetic_with(players, Some(knight)).unwrap(),
        )),
        mobs: Some(Arc::new(MobCatalog::of(&content.prefabs, &content.data))),
        world_content: Some(Arc::clone(&content)),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let plain = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let gemmed = gemmed.load(Ordering::SeqCst);
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    // The class's own fist (class f2, Weapon_Fist).
    let fist = "equipment/starterweapon_bard";
    let stats = [
        StatName::PhysicalDamage,
        StatName::MaximumHealth,
        StatName::Stability,
        StatName::Light,
        StatName::Jump,
    ]
    .map(|stat| StatGiven {
        stat,
        amount: Some(2_000.0),
    });
    let class = || PuppetAction::Class {
        class: ClassName::new("bard").unwrap(),
    };
    let ability = |name: &str| PuppetAction::Ability {
        path: Some(PrefabPath::new(format!("{BARD}/{name}")).unwrap()),
        aim: None,
    };
    // A level 5 Bard with a fist weapon on.
    let bard = async |account: u64, log: &mut Vec<RawMessage>, world: &mut Client| {
        let puppet = add(&harness, account, true).await;
        let owner = AccountRef::Id(AccountId(account));
        let level = Request::LevelSet(LevelSetParams {
            account: owner.clone(),
            level: 5,
            class: Some(ClassName::new("bard").unwrap()),
        });
        let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
        act(&harness, puppet.id, class()).await;
        let switched = std::time::Instant::now();
        let settled = switched + Duration::from_secs(1);
        while let Some(left) = settled.checked_duration_since(std::time::Instant::now()) {
            if let Some(Read::Message(message)) = world.read(left).await {
                log.push(message);
            }
        }
        let prefab = PrefabPath::new(fist).unwrap();
        let grant = Request::GearGrant(GearGrantParams {
            account: owner,
            prefab: Some(prefab.clone()),
            item_type: None,
            rarity: Some(0),
            level: None,
            stats: stats.to_vec(),
            style: None,
            unchecked: true,
        });
        let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
        let equipped = act(&harness, puppet.id, PuppetAction::Equip { prefab }).await;
        assert_eq!(equipped.note.as_deref(), Some("equipped"));
        (puppet, switched)
    };
    let mut log = Vec::new();
    let (puppet, switched) = bard(plain, &mut log, &mut player.world).await;
    let me = puppet.entity;
    // What `log` adds to the puppet's effects of the Bard's.
    let added = |log: &[RawMessage]| -> BTreeMap<u64, String> {
        let patches = (log.iter()).flat_map(|m| (0..3).filter_map(|map| effects_of(m, me, map)));
        let entries = patches.flat_map(|patch| patch.entries);
        let added = entries.filter_map(|(id, change)| match change {
            Change::Replace(Val::Obj(entry)) => match entry.get(0, 0)? {
                Val::Prefab { path, .. } => Some((id, path.clone())),
                _ => None,
            },
            _ => None,
        });
        added.filter(|(_, path)| path.starts_with(BARD)).collect()
    };
    // The switch tells the Melody manager and the conversion alone of the passive and the f30.
    let mut told: Vec<String> = added(&log).into_values().collect();
    told.sort();
    let told_want = ["basic_attack_manager", "passive_weapon_conversion"];
    assert_eq!(told, told_want.map(|name| format!("{BARD}/{name}")));

    // A still fae, the puppet 1.5 blocks off it, facing it.
    let fae = MobName::new("fae").unwrap();
    let spawn = PuppetAction::Spawn { mob: fae, count: 1 };
    act(&harness, puppet.id, spawn).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mob = status(&harness, puppet.id).await.mobs[0].clone();
    let [x, y, z] = mob.position;
    let stand = |off: f32| PuppetAction::Teleport { x, y, z: z - off };
    let face = PuppetAction::Face { yaw_degrees: 0.0 };
    act(&harness, puppet.id, stand(1.5)).await;
    act(&harness, puppet.id, face.clone()).await;
    let swing = format!("{BARD}/basic_attack");
    let first = dealt_on(&harness, puppet.id, &swing, &mob).await;
    // Its Spell: the weapon's Physical, converted, and the base.
    let spell = (first - 250.0) / 2.5;
    eprintln!("the first tier dealt {first}, Spell {spell}");
    assert!(spell > 2_000.0, "{spell}");

    // The fuel 14 changes and the window adds the watcher sees, as they come.
    let melody = |m: &RawMessage| {
        let event = m.type_id == wire::WorldNetEvent::TYPE_ID;
        let (who, name, params) = event.then(|| server_event(m))?;
        match (name.as_str(), params.as_slice()) {
            ("OnFuelChanged", [Param::Uint(14), _, Param::F32(new)]) if who == me => Some(*new),
            _ => None,
        }
    };
    let at = |want: f32| move |log: &[RawMessage]| log.iter().any(|m| melody(m) == Some(want));
    let window = format!("{BARD}/bardsong_trigger_primary");
    let windowed = |log: &[RawMessage]| added(log).values().any(|path| *path == window);
    // Epic Riff, once the switch's 10 s for it have run: Melody 1 and Bardsong.
    tokio::time::sleep(SWITCHED.saturating_sub(switched.elapsed())).await;
    act(&harness, puppet.id, ability("ultimate_song")).await;
    let bardsong = format!("{BARD}/bardsong");
    let mut log = until_all(&mut player.world, |log| {
        at(1.0)(log) && added(log).values().any(|path| *path == bardsong)
    })
    .await;
    // A Nimble Dance in each of two windows: Melody 2, then 3 and the second tier's swap.
    for want in [2.0, 3.0] {
        log = until_all(&mut player.world, windowed).await;
        act(&harness, puppet.id, ability("nimble_dance")).await;
        log.extend(until_all(&mut player.world, at(want)).await);
    }
    let swap = format!("{BARD}/basic_attack_swap_2");
    let swapped = |log: &[RawMessage]| added(log).values().any(|path| *path == swap);
    if !swapped(&log) {
        until_all(&mut player.world, swapped).await;
    }
    let second = dealt_on(&harness, puppet.id, &swing, &mob).await;
    assert!((second - (250.0 + spell * 4.5)).abs() <= 5.0, "{second}");

    // A crystal stands and puts Crystal Pop on the bar; Crystal Pop kills it, its swap's end told.
    act(&harness, puppet.id, stand(4.0)).await;
    act(&harness, puppet.id, ability("singing_crystal")).await;
    let crystal = format!("{BARD}/singing_crystal_npc");
    let born = |log: &[RawMessage]| {
        let spawned = log.iter().filter_map(reading::parse_object_spawn);
        let mut crystals = spawned.filter(|shown| shown.asset_path.as_deref() == Some(&crystal));
        crystals.next().map(|shown| shown.entity)
    };
    let pop = format!("{BARD}/singing_crystal_ability_swap");
    let popper = |log: &[RawMessage]| added(log).into_iter().find(|(_, path)| *path == pop);
    let log = until_all(&mut player.world, |log| {
        born(log).is_some() && popper(log).is_some()
    })
    .await;
    let (crystal, (held, _)) = (born(&log).unwrap(), popper(&log).unwrap());
    act(&harness, puppet.id, ability("singing_crystal_teleport")).await;
    until_all(&mut player.world, |log| {
        let gone = (log.iter()).any(|m| reading::parse_object_despawn(m) == Some(crystal));
        gone && (0..3).any(|map| removed_from(log, me, map, held))
    })
    .await;
    let back = act(&harness, puppet.id, ability("singing_crystal")).await;
    assert!(back.note.is_some_and(|note| note.starts_with("used")));

    // 4 blocks off the fae: the plain swing, 2 long, does not reach it; the gem's, 6 long, does.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = status(&harness, puppet.id).await.hits_dealt;
    act(&harness, puppet.id, ability("basic_attack")).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(status(&harness, puppet.id).await.hits_dealt, before);
    let (gem, _) = bard(gemmed, &mut Vec::new(), &mut player.world).await;
    act(&harness, gem.id, stand(4.0)).await;
    act(&harness, gem.id, face).await;
    dealt_on(&harness, gem.id, &swing, &mob).await;
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_fae_trickster`. A level 5 puppet of the install's Fae Trickster, listed since
/// faetrickster step FT6, with its staff, by a fae that neither dies nor moves. The switch tells
/// its dodge listener. Its left mouse shoots the plain bullet; after the fae's hit the weak one,
/// and the plain one again once 4 s pass with no hit. Two jumps 2 s apart add the glide, which
/// goes 5 s after the second. Blink leaves its decoy where it stood, gone 4 s on, moves the puppet
/// where the world's blink put it and tells it its energy. Glitterbomb at the fae blasts and stuns
/// it 0.5 s; Faerie Dance plants 3 staves, gone 15 s on. A switch to the knight ends the dodge
/// listener at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_fae_trickster_shoots_weakly_when_hit_glides_blinks_bombs_and_dances() {
    use std::sync::Arc;
    use trove_admin::{GearGrantParams, LevelSetParams, MobName, PrefabPath};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const FAE: &str = "abilities/trickster";
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut content = Arc::unwrap_or_clone(content);
    // Faes that neither die nor move, and hurt little.
    let mobs = include_str!("../../../data/mobs.yaml");
    let mobs = mobs.replace("  health: 1100 ", "  health: 1000000000 ");
    let mobs = mobs.replace("    8: 68.0 ", "    8: 0.01 ");
    let tuning = include_str!("../../../data/tuning.yaml");
    let tuning = tuning.replace("mob_hit_share: 0.03 ", "mob_hit_share: 0.001 ");
    let tuning = tuning.replace("walk_speed: 2.04 ", "walk_speed: 0.0003 ");
    let (biomes, traps) = (
        include_str!("../../../data/biomes.yaml"),
        include_str!("../../../data/traps.yaml"),
    );
    content.data = Arc::new(trove_world::data::Data::parse(&mobs, biomes, &tuning, traps).unwrap());
    let content = Arc::new(content);
    let mut base = BaseStats::of(trove_world::data::Data::builtin());
    base.0[trove_world::stats::ENERGY_REGEN] = 5_000.0;
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let knight = 0;
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(
            troved::HubEntry::synthetic_with(players.with_world(&content), Some(knight)).unwrap(),
        )),
        mobs: Some(Arc::new(MobCatalog::of(&content.prefabs, &content.data))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, account, true).await;
    let me = puppet.entity;
    let owner = AccountRef::Id(AccountId(account));
    let level = Request::LevelSet(LevelSetParams {
        account: owner.clone(),
        level: 5,
        class: Some(ClassName::new("faetrickster").unwrap()),
    });
    let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    let class = |name: &str| PuppetAction::Class {
        class: ClassName::new(name).unwrap(),
    };
    let ability = |name: &str, aim: Option<[f32; 3]>| PuppetAction::Ability {
        path: Some(PrefabPath::new(format!("{FAE}/{name}")).unwrap()),
        aim,
    };
    // The spawns of `name` in `log`, each's id and place; whether `log` despawns `id`; the entry of
    // the effect `name` that `log` adds to `holder`, and whether it removes `entry`.
    let spawns = |log: &[RawMessage], name: &str| -> Vec<(u64, [f32; 3])> {
        let path = Some(format!("{FAE}/{name}"));
        let shown = log.iter().filter_map(reading::parse_object_spawn);
        let named = shown.filter(|shown| shown.asset_path == path);
        named
            .filter_map(|it| Some((it.entity, it.position?)))
            .collect()
    };
    let gone = |log: &[RawMessage], id| {
        log.iter()
            .any(|m| reading::parse_object_despawn(m) == Some(id))
    };
    let held = |log: &[RawMessage], holder, name: &str| {
        let path = format!("{FAE}/{name}");
        (0..3).find_map(|map| Some((map, added_to(log, holder, map, &path)?)))
    };
    let ended =
        |log: &[RawMessage], holder, (map, id)| removed_from(log, holder, map, id).then_some(());
    let first = |log: &[RawMessage], name: &str| spawns(log, name).first().copied();
    let world = &mut player.world;

    // The switch tells the dodge listener; a staff on, 24 blocks off, the plain bullet.
    act(&harness, puppet.id, class("faetrickster")).await;
    let switched = std::time::Instant::now();
    let listener = |log: &[RawMessage]| held(log, me, "dodge_slowfall_listener");
    let (_, listener) = until_seen(world, TIMEOUT, listener).await;
    let staff = PrefabPath::new("equipment/starterweapon_trickster").unwrap();
    let grant = Request::GearGrant(GearGrantParams {
        account: owner,
        prefab: Some(staff.clone()),
        item_type: None,
        rarity: Some(0),
        level: None,
        stats: Vec::new(),
        style: None,
        unchecked: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
    act(&harness, puppet.id, PuppetAction::Equip { prefab: staff }).await;
    let [x, y, z] = status(&harness, puppet.id).await.position;
    let teleport = |x, y, z| PuppetAction::Teleport { x, y, z };
    act(&harness, puppet.id, teleport(x + 24.0, y, z)).await;
    act(&harness, puppet.id, ability("basic_attack", None)).await;
    until_seen(world, TIMEOUT, |log| first(log, "bullet_basic_attack")).await;

    // Landed, two jumps 2 s apart: the glide, which goes 5 s after the second.
    tokio::time::sleep(Duration::from_secs(1)).await;
    act(&harness, puppet.id, PuppetAction::Jump).await;
    let (_, glide) = until_seen(world, TIMEOUT, |log| held(log, me, "jump_slowfall")).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    act(&harness, puppet.id, PuppetAction::Jump).await;
    let jumped = std::time::Instant::now();
    until_seen(world, TIMEOUT, |log| ended(log, me, glide)).await;
    let glided = jumped.elapsed().as_secs_f32();
    assert!((4.75..=5.5).contains(&glided), "{glided}");

    // Blink: its decoy where it stood, gone 4 s on, its energy told.
    let before = energy_told(&harness, puppet.id).await;
    let from = status(&harness, puppet.id).await.position;
    act(&harness, puppet.id, ability("blink", None)).await;
    let (_, (decoy, at)) = until_seen(world, TIMEOUT, |log| first(log, "blink_effect_decoy")).await;
    let born = std::time::Instant::now();
    let apart =
        |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
    assert!(apart(at, from) < 0.5, "{at:?} {from:?}");
    until_seen(world, TIMEOUT, |log| gone(log, decoy).then_some(())).await;
    let lasted = born.elapsed().as_secs_f32();
    assert!((3.75..=4.5).contains(&lasted), "{lasted}");
    assert!(apart(status(&harness, puppet.id).await.position, from) > 1.0);
    assert!(energy_told(&harness, puppet.id).await > before);

    // A fae 1.5 blocks ahead: its hit, then the weak bullet; Glitterbomb blasts and stuns it 0.5 s.
    let fae = PuppetAction::Spawn {
        mob: MobName::new("fae").unwrap(),
        count: 1,
    };
    act(&harness, puppet.id, fae).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mob = status(&harness, puppet.id).await.mobs[0].clone();
    let [x, y, z] = mob.position;
    act(&harness, puppet.id, teleport(x, y, z - 1.5)).await;
    act(&harness, puppet.id, PuppetAction::Face { yaw_degrees: 0.0 }).await;
    let swap = |log: &[RawMessage]| held(log, me, "effect_trickster_evade_debuff");
    let (_, swap) = until_seen(world, TIMEOUT * 3, swap).await;
    let middle = Some([x, y + 1.0, z]);
    act(&harness, puppet.id, ability("basic_attack", middle)).await;
    let weak = |log: &[RawMessage]| first(log, "bullet_basic_attack_debuffed");
    until_seen(world, TIMEOUT, weak).await;
    act(&harness, puppet.id, ability("glitterbomb", middle)).await;
    let stun = |log: &[RawMessage]| held(log, mob.entity, "glitterbomb_effect_stun");
    let (bombed, stun) = until_seen(world, TIMEOUT, stun).await;
    let stunned = std::time::Instant::now();
    assert!(first(&bombed, "glitterbomb_effect_explosion").is_some());
    until_seen(world, TIMEOUT, |log| ended(log, mob.entity, stun)).await;
    let stun_lasted = stunned.elapsed().as_secs_f32();
    assert!((0.25..=1.0).contains(&stun_lasted), "{stun_lasted}");
    // 24 blocks off it, 4 s on, the plain bullet again.
    act(&harness, puppet.id, teleport(x + 24.0, y, z)).await;
    until_seen(world, TIMEOUT, |log| ended(log, me, swap)).await;
    act(&harness, puppet.id, ability("basic_attack", None)).await;
    until_seen(world, TIMEOUT, |log| first(log, "bullet_basic_attack")).await;

    // Faerie Dance, once the switch's start of its own 30 s has run (FACT `FUN_1406479d0`): 3
    // staves, gone 15 s on.
    tokio::time::sleep(Duration::from_secs(31).saturating_sub(switched.elapsed())).await;
    act(&harness, puppet.id, ability("summon_turrets", None)).await;
    let staves = |log: &[RawMessage]| Some(spawns(log, "summon_turrets_effect_turret"));
    let (_, staves) = until_seen(world, TIMEOUT, |l| staves(l).filter(|s| s.len() == 3)).await;
    let planted = std::time::Instant::now();
    let all_gone = |log: &[RawMessage]| staves.iter().all(|(id, _)| gone(log, *id)).then_some(());
    until_seen(world, TIMEOUT * 2, all_gone).await;
    let stood = planted.elapsed().as_secs_f32();
    assert!((14.5..=16.0).contains(&stood), "{stood}");

    // A switch to the knight ends the dodge listener in the switch.
    let switched = std::time::Instant::now();
    act(&harness, puppet.id, class("knight")).await;
    until_seen(world, TIMEOUT, |log| ended(log, me, listener)).await;
    assert!(switched.elapsed() <= Duration::from_millis(500));
}

/// The messages `conn` reads, a mob's chatter too, until `found` finds something in them all,
/// within `within`: them and what it found.
async fn until_seen<T>(
    conn: &mut Client,
    within: Duration,
    found: impl Fn(&[RawMessage]) -> Option<T>,
) -> (Vec<RawMessage>, T) {
    let (deadline, mut log) = (std::time::Instant::now() + within, Vec::new());
    loop {
        if let Some(it) = found(&log) {
            return (log, it);
        }
        let late = std::time::Instant::now() >= deadline;
        assert!(!late, "not seen in {within:?}");
        match conn.read(Duration::from_secs(1)).await {
            Some(Read::Message(message)) => log.push(message),
            Some(Read::Closed) => panic!("the server closed the connection"),
            None => {}
        }
    }
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_lunar_lancer`. A level 5 puppet of the install's Lunar Lancer, listed since
/// lunarlancer step LL10, with its spear, away from the watcher. Its Grapple at the ground ahead:
/// the hook, the attach and the landing's blast, and Moon Power 8. Lunar Leap: 21, its slow fall
/// and the grapple's swap, gone 4 s on. Its swings at a pack of faes that neither die nor move
/// raise the moon by the targets they hit, to 99. Lunarform: fuel 7 at 1, the form's rig and its
/// box 1.5 times the player's. In it, Eclipse Spear leaves its spear, the combo hits, Lunar Slam
/// stuns a fae, each spending, and Blessing of the Moon by a second puppet puts the friends' aura
/// on it; the drain then ends the form, before its 30 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_lunar_lancer_fills_the_moon_grapples_leaps_and_plays_lunarform() {
    use std::sync::Arc;
    use trove_admin::{GearGrantParams, LevelSetParams, MobName, PrefabPath};
    use trove_entity::wires::STATS;
    use trove_entity::{Change, UpdateView, Val};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const LANCER: &str = "abilities/lunarlancer/revamp";
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut content = Arc::unwrap_or_clone(content);
    // Faes that neither die nor move, and hurt little.
    let mobs = include_str!("../../../data/mobs.yaml");
    let mobs = mobs.replace("  health: 1100 ", "  health: 1000000000 ");
    let mobs = mobs.replace("    8: 68.0 ", "    8: 0.01 ");
    let tuning = include_str!("../../../data/tuning.yaml");
    let tuning = tuning.replace("mob_hit_share: 0.03 ", "mob_hit_share: 0.001 ");
    let tuning = tuning.replace("walk_speed: 2.04 ", "walk_speed: 0.0003 ");
    let (biomes, traps) = (
        include_str!("../../../data/biomes.yaml"),
        include_str!("../../../data/traps.yaml"),
    );
    content.data = Arc::new(trove_world::data::Data::parse(&mobs, biomes, &tuning, traps).unwrap());
    let content = Arc::new(content);
    let base = BaseStats::of(trove_world::data::Data::builtin());
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let players = (players.with_world(&content)).with_swapped_swings(&install, &content.abilities);
    let knight = 0;
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(
            troved::HubEntry::synthetic_with(players, Some(knight)).unwrap(),
        )),
        mobs: Some(Arc::new(MobCatalog::of(&content.prefabs, &content.data))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let friend = harness.allow_and_skip(FRIEND_ACCOUNT, "Friend").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, account, true).await;
    let friend = add(&harness, friend, true).await;
    let me = puppet.entity;
    let owner = AccountRef::Id(AccountId(account));
    let level = Request::LevelSet(LevelSetParams {
        account: owner.clone(),
        level: 5,
        class: Some(ClassName::new("lunarlancer").unwrap()),
    });
    let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    let ability = |name: &str, aim: Option<[f32; 3]>| PuppetAction::Ability {
        path: Some(PrefabPath::new(format!("{LANCER}/{name}")).unwrap()),
        aim,
    };
    let teleport = |[x, y, z]: [f32; 3]| PuppetAction::Teleport { x, y, z };
    // The first spawn of `name` in `log`; the entry of the effect `name` that `log` adds to
    // `holder`, and whether it removes `entry`; whether `log` tells fuel 7 at `want`; the form's
    // head on the puppet's rig at its body's scale, under 1 (glitches step GL3), and its box (0x2A
    // f0) made 1.5 times the player's; the friends' aura's
    // +1000 Stability on the friend's stats.
    let born = |log: &[RawMessage], name: &str| {
        let path = Some(format!("{LANCER}/{name}"));
        let mut shown = log.iter().filter_map(reading::parse_object_spawn);
        shown
            .find(|shown| shown.asset_path == path)
            .map(|it| it.entity)
    };
    let held = |log: &[RawMessage], holder, name: &str| {
        let path = format!("{LANCER}/{name}");
        (0..3).find_map(|map| Some((map, added_to(log, holder, map, &path)?)))
    };
    let ended =
        |log: &[RawMessage], holder, (map, id)| removed_from(log, holder, map, id).then_some(());
    let moon = |want: f32| {
        move |log: &[RawMessage]| {
            let fuel = |m: &RawMessage| {
                let event = m.type_id == wire::WorldNetEvent::TYPE_ID;
                let (who, name, params) = event.then(|| server_event(m))?;
                match (name.as_str(), params.as_slice()) {
                    ("OnFuelChanged", [Param::Uint(7), _, Param::F32(new)]) if who == me => {
                        Some(*new)
                    }
                    _ => None,
                }
            };
            log.iter().any(|m| fuel(m) == Some(want)).then_some(())
        }
    };
    let rig = |log: &[RawMessage]| {
        log.iter().find_map(|m| {
            let update = wire::WorldEntityUpdate::from_raw(m).ok()?;
            (update.entity_or_container_id as u64 == me).then_some(())?;
            let view = UpdateView::parse_lenient(&update.state).ok()?;
            let rig = view.component(0x50)?;
            // The rig is kept: its parts change in place, its skeleton (f0) not at all.
            (!rig.fields(0).contains(&0)).then_some(())?;
            let parts = rig.patch(0, 1)?.entries;
            parts.iter().find_map(|(_, part)| match part {
                Change::Replace(Val::Obj(part)) => match (part.get(0, 1)?, part.get(0, 3)?) {
                    (Val::Str(at), Val::F32(scale)) => {
                        (at == "AP_head" && *scale < 1.0).then_some(())
                    }
                    _ => None,
                },
                _ => None,
            })
        })
    };
    let sized = |log: &[RawMessage]| {
        let grown = troved::world::content::PLAYER_BOUNDS.map(|side| side * 1.5);
        log.iter().find_map(|m| {
            let update = wire::WorldEntityUpdate::from_raw(m).ok()?;
            (update.entity_or_container_id as u64 == me).then_some(())?;
            let view = UpdateView::parse_lenient(&update.state).ok()?;
            match view.component(0x2A)?.field(0)? {
                Val::Floats(size) => (size.as_slice() == grown).then_some(()),
                _ => None,
            }
        })
    };
    let aura = |log: &[RawMessage]| {
        log.iter().find_map(|m| {
            let update = wire::WorldEntityUpdate::from_raw(m).ok()?;
            (update.entity_or_container_id as u64 == friend.entity).then_some(())?;
            let view = UpdateView::parse_lenient(&update.state).ok()?;
            let patch = view.component(STATS)?.patch(0, 1)?;
            patch.entries.iter().find_map(|(_, change)| match change {
                Change::Replace(Val::Obj(modifier)) => {
                    (modifier.get(0, 2) == Some(&Val::F32(1_000.0))).then_some(())
                }
                _ => None,
            })
        })
    };
    let energy = async || status(&harness, puppet.id).await.energy;
    let until_energy = async |want: &dyn Fn(i64) -> bool| {
        let deadline = std::time::Instant::now() + TIMEOUT;
        loop {
            let now = energy().await;
            if now.is_some_and(want) {
                return now.unwrap();
            }
            assert!(std::time::Instant::now() < deadline, "energy {now:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let world = &mut player.world;

    // The switch puts the moon at 0; the spear on, 24 blocks off the watcher.
    let class = ClassName::new("lunarlancer").unwrap();
    act(&harness, puppet.id, PuppetAction::Class { class }).await;
    let switched = std::time::Instant::now();
    until_energy(&|energy| energy == 0).await;
    let spear = PrefabPath::new("equipment/starterweapon_lunarlancer").unwrap();
    let grant = Request::GearGrant(GearGrantParams {
        account: owner,
        prefab: Some(spear.clone()),
        item_type: None,
        rarity: Some(0),
        level: None,
        stats: Vec::new(),
        style: None,
        unchecked: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
    act(&harness, puppet.id, PuppetAction::Equip { prefab: spear }).await;
    let [x, y, z] = status(&harness, puppet.id).await.position;
    act(&harness, puppet.id, teleport([x + 24.0, y, z])).await;
    act(&harness, puppet.id, PuppetAction::Face { yaw_degrees: 0.0 }).await;

    // Grapple, once the switch's 4 s have run, at the ground 6 ahead: the hook, its attach, the
    // landing's blast where it pulled the puppet, and 8.
    tokio::time::sleep(Duration::from_millis(5_500).saturating_sub(switched.elapsed())).await;
    let ground = Some([x + 24.0, y - 0.5, z + 6.0]);
    act(&harness, puppet.id, ability("spear_throw_delegate", ground)).await;
    let blast = |log: &[RawMessage]| born(log, "spear_throw_grapple_effect_explosion");
    let (log, _) = until_seen(world, TIMEOUT, blast).await;
    assert!(born(&log, "spear_throw_grapple_effect_projectile").is_some());
    assert!(born(&log, "spear_throw_grapple_effect_attach").is_some());
    assert_eq!(until_energy(&|energy| energy > 0).await, 8);
    assert!(status(&harness, puppet.id).await.position[2] > z + 3.0);

    // Lunar Leap: 21, its slow fall and the grapple's swap, gone 4 s on.
    act(&harness, puppet.id, ability("lunar_leap_delegate", None)).await;
    let swapped = |log: &[RawMessage]| held(log, me, "lunar_leap_effect_grapple_swap");
    let (log, swap) = until_seen(world, TIMEOUT, swapped).await;
    let leapt = std::time::Instant::now();
    assert!(held(&log, me, "lunar_leap_effect_slowfall").is_some());
    assert_eq!(until_energy(&|energy| energy > 8).await, 21);
    until_seen(world, TIMEOUT, |log| ended(log, me, swap)).await;
    let swap_lasted = leapt.elapsed().as_secs_f32();
    assert!((3.5..=4.75).contains(&swap_lasted), "{swap_lasted}");

    // A pack of faes ahead: each swing raises the moon by the targets it hits, up to 99.
    let mob = MobName::new("fae").unwrap();
    let spawn = PuppetAction::Spawn { mob, count: 5 };
    for _ in 0..2 {
        act(&harness, puppet.id, spawn.clone()).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let pack = status(&harness, puppet.id).await.mobs;
    let n = pack.len() as f32;
    let centre = [0, 1, 2].map(|k| pack.iter().map(|mob| mob.position[k]).sum::<f32>() / n);
    act(
        &harness,
        puppet.id,
        teleport([centre[0], centre[1], centre[2] - 1.5]),
    )
    .await;
    act(&harness, puppet.id, PuppetAction::Face { yaw_degrees: 0.0 }).await;
    let swing = async || {
        let before = status(&harness, puppet.id).await;
        act(&harness, puppet.id, ability("basic_melee_delegate", None)).await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        let after = status(&harness, puppet.id).await;
        let gained = after.energy.unwrap_or(0) - before.energy.unwrap_or(0);
        (gained, after.hits_dealt - before.hits_dealt)
    };
    let (gained, hits) = swing().await;
    eprintln!("the first swing hit {hits} of {n} faes");
    assert!(hits > 0 && gained == hits as i64, "{gained} {hits}");
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    while energy().await.is_some_and(|energy| energy < 99) {
        assert!(std::time::Instant::now() < deadline, "{:?}", energy().await);
        swing().await;
    }

    // Lunarform: fuel 7 at 1, the form's rig and its size.
    act(&harness, puppet.id, ability("moon_blessing_delegate", None)).await;
    let (mut log, ()) = until_seen(world, TIMEOUT, moon(1.0)).await;
    let formed = std::time::Instant::now();
    if rig(&log).is_none() {
        log.extend(until_seen(world, TIMEOUT, rig).await.0);
    }
    if sized(&log).is_none() {
        until_seen(world, TIMEOUT, sized).await;
    }

    // Eclipse Spear at a fae, its spear; the combo hits; Lunar Slam by a fae stuns it.
    let fae = pack[0].clone();
    let [fx, fy, fz] = fae.position;
    let (before, middle) = (energy().await.unwrap(), Some([fx, fy + 1.0, fz]));
    act(&harness, puppet.id, ability("spear_throw_delegate", middle)).await;
    let spear = |log: &[RawMessage]| born(log, "spear_throw_transformed_effect_spear");
    until_seen(world, TIMEOUT, spear).await;
    assert!(before - energy().await.unwrap() >= 10);
    let (_, hits) = swing().await;
    assert!(hits > 0);
    let before = energy().await.unwrap();
    act(&harness, puppet.id, teleport([fx, fy, fz - 1.0])).await;
    act(&harness, puppet.id, ability("lunar_leap_delegate", None)).await;
    let stun = |log: &[RawMessage]| held(log, fae.entity, "lunar_leap_transformed_stun");
    until_seen(world, TIMEOUT, stun).await;
    assert!(before - energy().await.unwrap() >= 10);

    // Blessing of the Moon by the friend, 24 blocks the other way: the friends' aura on it.
    let by_friend = [x - 24.0, y, z];
    act(&harness, friend.id, teleport(by_friend)).await;
    act(&harness, puppet.id, teleport([x - 22.0, y, z])).await;
    let blessing = ability("moon_blessing_transformed", Some(by_friend));
    act(&harness, puppet.id, blessing).await;
    until_seen(world, TIMEOUT, aura).await;

    // The drain ends the form before its 30 s.
    until_seen(world, Duration::from_secs(30), moon(0.0)).await;
    assert!(formed.elapsed() < Duration::from_secs(29));
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_vanguardian`. A level 5 puppet of the install's Vanguardian, listed since crimefighter
/// step CF6, with its fists, by a fae that neither dies nor walks, watched by a client. Force
/// Flash unlocks at level 3 in the install's class. Three punches put the third punch's override
/// on it at the third. Force Flash 5 s after the switch is cancelled and tells nothing; Plasma
/// Blast then blasts and costs 40. Force Flash, once the switch's 20 s for its tier have run,
/// pulls the fae from 6 blocks, told faster than a fae walks, to within 1 block, tells its buff's
/// three mods and six explosions 1 s apart, each hitting the fae once. Laser Leap puts fuel 9 at 1
/// and the ranged swap on (its bar rebuild not checked), and fills the energy; the left mouse then
/// shoots and Eyebeam strikes once for 70, and key 1 is Fired Up: its buff, no explosion. A switch
/// to the knight and back puts the ranged swap on again. Hero's Charge puts fuel 9 at 0 and the
/// melee boost's mods back, and pulls the fae from 6 blocks. A puppet clicks, so its shots never
/// reach a hold's fourth, the burst.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_vanguardian_punches_blasts_pulls_leaps_to_range_and_charges_back() {
    use std::sync::Arc;
    use trove_admin::{GearGrantParams, LevelSetParams, MobName, PrefabPath};
    use trove_content::tables;
    use trove_entity::wires::STATS;
    use trove_entity::{Change, UpdateView, Val};
    use trove_world::mobs::TICK;
    use trove_world::stats::NAMES as STAT_NAMES;
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const CF: &str = "abilities/crimefighter";
    // A fae's walk in the data (tuning.yaml), which the test turns down.
    const WALK: f32 = 2.04;
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    // Force Flash unlocks at level 3 (FACT), one of the three reasons key 1 looks dead.
    let class = install.read(&format!("{}/crimefighter.binfab", tables::CLASS_DIR));
    let look = tables::class_look(&class.expect("the class reads")).expect("its look");
    let flash = tables::prefab_key(&format!("{CF}/super_buff"));
    let unlocks = |(_, paths): &(&u64, &Vec<String>)| {
        paths.iter().any(|path| tables::prefab_key(path) == flash)
    };
    let unlocked = look.abilities.iter().find(unlocks).map(|(at, _)| *at);
    assert_eq!(unlocked, Some(3));
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut content = Arc::unwrap_or_clone(content);
    // Faes that neither die nor walk, and hurt little.
    let mobs = include_str!("../../../data/mobs.yaml");
    let mobs = mobs.replace("  health: 1100 ", "  health: 1000000000 ");
    let mobs = mobs.replace("    8: 68.0 ", "    8: 0.01 ");
    let tuning = include_str!("../../../data/tuning.yaml");
    let tuning = tuning.replace("mob_hit_share: 0.03 ", "mob_hit_share: 0.001 ");
    let tuning = tuning.replace(&format!("walk_speed: {WALK} "), "walk_speed: 0.0003 ");
    let (biomes, traps) = (
        include_str!("../../../data/biomes.yaml"),
        include_str!("../../../data/traps.yaml"),
    );
    content.data = Arc::new(trove_world::data::Data::parse(&mobs, biomes, &tuning, traps).unwrap());
    let content = Arc::new(content);
    // No base regeneration, so the energy moves little between two tells.
    let mut base = BaseStats::of(trove_world::data::Data::builtin());
    base.0[trove_world::stats::ENERGY_REGEN] = 0.0;
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let players = (players.with_world(&content)).with_swapped_swings(&install, &content.abilities);
    let knight = 0;
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(
            troved::HubEntry::synthetic_with(players, Some(knight)).unwrap(),
        )),
        mobs: Some(Arc::new(MobCatalog::of(&content.prefabs, &content.data))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, account, true).await;
    let me = puppet.entity;
    let owner = AccountRef::Id(AccountId(account));
    let level = Request::LevelSet(LevelSetParams {
        account: owner.clone(),
        level: 5,
        class: Some(ClassName::new("crimefighter").unwrap()),
    });
    let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    let class = |name: &str| PuppetAction::Class {
        class: ClassName::new(name).unwrap(),
    };
    let ability = |name: &str, aim: Option<[f32; 3]>| PuppetAction::Ability {
        path: Some(PrefabPath::new(format!("{CF}/{name}")).unwrap()),
        aim,
    };
    let teleport = |[x, y, z]: [f32; 3]| PuppetAction::Teleport { x, y, z };
    // Whether `log` spawns `name`; the entry of the effect `name` that `log` adds to `holder`;
    // whether it tells fuel 9 at `want`; a modifier of stat `stat` by `amount` added to the
    // puppet's stats; a velocity of `mob` told faster than a fae walks, towards `to` from `from`.
    let born = |log: &[RawMessage], name: &str| {
        let path = Some(format!("{CF}/{name}"));
        let mut shown = log.iter().filter_map(reading::parse_object_spawn);
        shown.any(|shown| shown.asset_path == path).then_some(())
    };
    let held = |log: &[RawMessage], holder, name: &str| {
        let path = format!("{CF}/{name}");
        (0..3).find_map(|map| added_to(log, holder, map, &path))
    };
    let stance = |want: f32| {
        move |log: &[RawMessage]| {
            let fuel = |m: &RawMessage| {
                let event = m.type_id == wire::WorldNetEvent::TYPE_ID;
                let (who, name, params) = event.then(|| server_event(m))?;
                match (name.as_str(), params.as_slice()) {
                    ("OnFuelChanged", [Param::Uint(9), _, Param::F32(new)]) if who == me => {
                        Some(*new)
                    }
                    _ => None,
                }
            };
            log.iter().any(|m| fuel(m) == Some(want)).then_some(())
        }
    };
    let modded = |log: &[RawMessage], stat: i64, amount: f32| {
        log.iter().find_map(|m| {
            let update = wire::WorldEntityUpdate::from_raw(m).ok()?;
            (update.entity_or_container_id as u64 == me).then_some(())?;
            let view = UpdateView::parse_lenient(&update.state).ok()?;
            let patch = view.component(STATS)?.patch(0, 1)?;
            patch.entries.iter().find_map(|(_, change)| match change {
                Change::Replace(Val::Obj(modifier)) => (modifier.get(0, 0)
                    == Some(&Val::Int(stat))
                    && modifier.get(0, 2) == Some(&Val::F32(amount)))
                .then_some(()),
                _ => None,
            })
        })
    };
    let pulled = |log: &[RawMessage], mob: u64, to: [f32; 3], from: [f32; 3]| {
        log.iter().find_map(|m| {
            let event = m.type_id == wire::WorldNetEvent::TYPE_ID;
            let (who, name, params) = event.then(|| server_event(m))?;
            let [Param::Vec3f([vx, _, vz])] = params.as_slice() else {
                return None;
            };
            let towards = vx * (to[0] - from[0]) + vz * (to[2] - from[2]) > 0.0;
            (who == mob && name == "SetVelocity" && vx.hypot(*vz) > WALK && towards).then_some(())
        })
    };
    let energy = async || status(&harness, puppet.id).await.energy;
    // The energy told after the `since`th `SetCombatEnergyLocal`.
    let energy_after = async |since: u64| {
        let deadline = std::time::Instant::now() + TIMEOUT;
        while energy_told(&harness, puppet.id).await <= since {
            assert!(std::time::Instant::now() < deadline, "no energy told");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        energy().await.expect("told")
    };
    // The fae's place and its distance from the puppet.
    let fae_at = async |fae: u64| {
        let now = status(&harness, puppet.id).await;
        let seen = now.mobs.iter().find(|mob| mob.entity == fae).expect("seen");
        (seen.position, seen.distance)
    };
    let world = &mut player.world;

    // The switch, the fists on, 24 blocks off the watcher, a fae 1.5 blocks ahead.
    act(&harness, puppet.id, class("crimefighter")).await;
    let switched = std::time::Instant::now();
    let fists = PrefabPath::new("equipment/starterweapon_crimefighter").unwrap();
    let grant = Request::GearGrant(GearGrantParams {
        account: owner,
        prefab: Some(fists.clone()),
        item_type: None,
        rarity: Some(0),
        level: None,
        stats: Vec::new(),
        style: None,
        unchecked: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
    act(&harness, puppet.id, PuppetAction::Equip { prefab: fists }).await;
    let [x, y, z] = status(&harness, puppet.id).await.position;
    act(&harness, puppet.id, teleport([x + 24.0, y, z])).await;
    let fae = PuppetAction::Spawn {
        mob: MobName::new("fae").unwrap(),
        count: 1,
    };
    act(&harness, puppet.id, fae).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let fae = status(&harness, puppet.id).await.mobs[0].entity;
    let ([fx, fy, fz], _) = fae_at(fae).await;
    let (ahead, six_off) = ([fx, fy, fz - 1.5], [fx, fy, fz - 6.0]);
    act(&harness, puppet.id, teleport(ahead)).await;
    act(&harness, puppet.id, PuppetAction::Face { yaw_degrees: 0.0 }).await;

    // Three punches, each begun while the last plays, each a hit, the third's override put on at
    // the third.
    let before = status(&harness, puppet.id).await.hits_dealt;
    for _ in 0..3 {
        act(&harness, puppet.id, ability("basic_attack", None)).await;
        tokio::time::sleep(Duration::from_millis(350)).await;
    }
    let third = |log: &[RawMessage]| held(log, me, "basic_attack_melee_third_combo");
    until_seen(world, TIMEOUT, third).await;
    assert_eq!(status(&harness, puppet.id).await.hits_dealt - before, 3);

    // Force Flash 5 s after the switch, past the picker's 4 s but not its tier's 20 s (FACT
    // `FUN_1406479d0`): cancelled to the puppet, and nothing told.
    let mut watched = Watched::default();
    tokio::time::sleep(Duration::from_millis(5_000).saturating_sub(switched.elapsed())).await;
    let cancels = async || {
        let (status, name) = (status(&harness, puppet.id).await, "CancelInteractionRPC");
        let told = status.received.iter().find(|m| m.name == name);
        told.map_or(0, |told| told.count)
    };
    let (from, cancelled) = (watched.log.len(), cancels().await);
    act(&harness, puppet.id, ability("super_buff", None)).await;
    watched.read_for(world, Duration::from_millis(1_200)).await;
    assert!(cancels().await > cancelled, "not cancelled");
    let early = &watched.log[from..];
    assert!(held(early, me, "super_buff_melee_effect").is_none());
    assert!(born(early, "super_buff_melee_explosion").is_none());

    // Plasma Blast in the same window: its explosion, and a spend told.
    let told = energy_told(&harness, puppet.id).await;
    act(&harness, puppet.id, ability("energy_blast", None)).await;
    let blasted = energy_after(told).await;
    until_seen(world, TIMEOUT, |log| {
        born(log, "energy_blast_ranged_explosion")
    })
    .await;

    // Force Flash 6 blocks from the fae, once the switch's 20 s for its melee tier have run
    // (FACT `FUN_1406dd9a0`): it is told coming faster than it walks, and comes within 1 block in
    // 1.5 s. Over its 6 s: its buff's three mods, six explosions 1 s apart give or take a tick,
    // and one hit on the fae from each.
    tokio::time::sleep(Duration::from_millis(20_500).saturating_sub(switched.elapsed())).await;
    act(&harness, puppet.id, teleport(six_off)).await;
    let from = watched.log.len();
    act(&harness, puppet.id, ability("super_buff", None)).await;
    let flashed = std::time::Instant::now();
    let pull = |log: &[RawMessage]| pulled(log, fae, six_off, [fx, fy, fz]);
    watched.until(world, from, pull).await;
    while fae_at(fae).await.1 > 1.0 {
        assert!(
            flashed.elapsed() < Duration::from_millis(1_500),
            "{:?}",
            fae_at(fae).await
        );
        watched.read_for(world, Duration::from_millis(20)).await;
    }
    let shockwaves = Duration::from_millis(6_500).saturating_sub(flashed.elapsed());
    watched.read_for(world, shockwaves).await;
    let (log, at) = (&watched.log[from..], &watched.at[from..]);
    let stat = |name: &str| STAT_NAMES.iter().position(|it| *it == name).unwrap() as i64;
    let (speed, taken) = (stat("MovementSpeed"), stat("IncomingDamageMod"));
    for (stat, amount) in [(speed, 40.0), (speed, 0.05), (taken, 0.75)] {
        assert!(modded(log, stat, amount).is_some(), "{stat} {amount}");
    }
    let blast = Some(format!("{CF}/super_buff_melee_explosion"));
    let blasts: Vec<_> = (log.iter().zip(at))
        .filter(|(m, _)| reading::parse_object_spawn(m).is_some_and(|it| it.asset_path == blast))
        .map(|(_, at)| *at)
        .collect();
    assert_eq!(blasts.len(), 6, "{blasts:?}");
    for pair in blasts.windows(2) {
        let apart = pair[1] - pair[0];
        assert!(apart.abs_diff(Duration::from_secs(1)) <= TICK, "{apart:?}");
    }
    // Each hit comes after its explosion, give or take a tick, and before the next.
    let by_me = Some(&Param::Int64(me as i64));
    let hit = |m: &RawMessage| received_by(m, fae).is_some_and(|it| it.get(1) == by_me);
    let hits = (log.iter().zip(at)).filter(|(m, _)| hit(m));
    let hits: Vec<_> = hits.map(|(_, at)| *at).collect();
    let pulse = |at: &std::time::Instant| blasts.iter().filter(|b| **b <= *at + TICK).count();
    let pulses: Vec<_> = hits.iter().map(pulse).collect();
    assert_eq!(pulses, [1, 2, 3, 4, 5, 6], "{hits:?} {blasts:?}");

    // Laser Leap, once Force Flash's 6 s of shockwaves have run, so that none hits below: fuel 9
    // at 1, the ranged swap, the energy full again.
    let told = energy_told(&harness, puppet.id).await;
    act(&harness, puppet.id, ability("transform", None)).await;
    let (log, ()) = until_seen(world, TIMEOUT, stance(1.0)).await;
    let swap = |log: &[RawMessage]| held(log, me, "effect_swap_abilities");
    if swap(&log).is_none() {
        until_seen(world, TIMEOUT, swap).await;
    }
    let full = energy_after(told).await;
    assert!(full > blasted, "{full} {blasted}");

    // Ranged: the left mouse shoots; Eyebeam at the fae strikes once for 70 and puts its debuff
    // on; Fired Up its buff.
    let fae_now = fae_at(fae).await.0;
    act(
        &harness,
        puppet.id,
        teleport([fae_now[0], fy, fae_now[2] - 1.5]),
    )
    .await;
    act(&harness, puppet.id, ability("basic_attack", None)).await;
    until_seen(world, TIMEOUT, |log| {
        born(log, "basic_attack_ranged_bullet")
    })
    .await;
    let (told, before) = (
        energy_told(&harness, puppet.id).await,
        status(&harness, puppet.id).await.hits_dealt,
    );
    act(&harness, puppet.id, ability("energy_blast", None)).await;
    assert_eq!(full - energy_after(told).await, 70);
    let debuff = |log: &[RawMessage]| held(log, fae, "energy_blast_melee_damage_multiplier_effect");
    until_seen(world, TIMEOUT, debuff).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(status(&harness, puppet.id).await.hits_dealt - before, 1);
    let from = watched.log.len();
    act(&harness, puppet.id, ability("super_buff", None)).await;
    let fired_up = |log: &[RawMessage]| held(log, me, "super_buff_ranged_effect");
    watched.until(world, from, fired_up).await;
    watched.read_for(world, Duration::from_millis(1_200)).await;
    let fired = &watched.log[from..];
    assert!(born(fired, "super_buff_melee_explosion").is_none());

    // A switch to the knight and back keeps the ranged stance: the swap is put on again.
    act(&harness, puppet.id, class("knight")).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    act(&harness, puppet.id, class("crimefighter")).await;
    let back = std::time::Instant::now();
    until_seen(world, TIMEOUT, swap).await;

    // Hero's Charge 6 blocks from the fae, once the switch's 10 s have run: fuel 9 at 0, the
    // melee boost's Max Health +50 % back, and the fae told coming faster than it walks.
    tokio::time::sleep(Duration::from_millis(10_500).saturating_sub(back.elapsed())).await;
    let ([fx, _, fz], _) = fae_at(fae).await;
    let six_off = [fx, fy, fz - 6.0];
    act(&harness, puppet.id, teleport(six_off)).await;
    act(&harness, puppet.id, ability("transform", None)).await;
    let boost = |log: &[RawMessage]| modded(log, trove_world::stats::MAX_HEALTH as i64, 0.5);
    let charged = |log: &[RawMessage]| {
        stance(0.0)(log)?;
        boost(log)?;
        pulled(log, fae, six_off, [fx, fy, fz])
    };
    until_seen(world, TIMEOUT, charged).await;

    // Plasma Blast twice more in melee, 0.3 s apart: the second spends 40 of what the first left.
    let told = energy_told(&harness, puppet.id).await;
    act(&harness, puppet.id, ability("energy_blast", None)).await;
    let left = energy_after(told).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let told = energy_told(&harness, puppet.id).await;
    act(&harness, puppet.id, ability("energy_blast", None)).await;
    assert_eq!(left - energy_after(told).await, 40);
}

/// The watcher's messages, each with when it came.
#[derive(Default)]
struct Watched {
    log: Vec<RawMessage>,
    at: Vec<std::time::Instant>,
}

impl Watched {
    /// `conn`'s messages for `wait`.
    async fn read_for(&mut self, conn: &mut Client, wait: Duration) {
        let until = std::time::Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return;
            }
            match conn.read(left).await {
                Some(Read::Message(message)) => {
                    self.log.push(message);
                    self.at.push(std::time::Instant::now());
                }
                Some(Read::Closed) => panic!("the server closed the connection"),
                None => return,
            }
        }
    }

    /// `conn`'s messages until `found` finds something in those from `from` on, within a
    /// [`TIMEOUT`].
    async fn until<T>(
        &mut self,
        conn: &mut Client,
        from: usize,
        found: impl Fn(&[RawMessage]) -> Option<T>,
    ) -> T {
        let deadline = std::time::Instant::now() + TIMEOUT;
        loop {
            if let Some(it) = found(&self.log[from..]) {
                return it;
            }
            assert!(std::time::Instant::now() < deadline, "not seen in time");
            self.read_for(conn, Duration::from_millis(50)).await;
        }
    }
}

/// The health `message` tells of `who`: a hit's or a heal's `SetHealthLocal`, or a regeneration's
/// health bar.
fn health_of(message: &RawMessage, who: u64) -> Option<f64> {
    if let Some((entity, health)) = reading::parse_health_update(message) {
        return (entity == who).then_some(health);
    }
    (message.type_id == wire::WorldNetEvent::TYPE_ID).then_some(())?;
    match server_event(message) {
        (at, name, params) if at == who && name == "SetHealthLocal" => match params[..] {
            [Param::Int64(health)] => Some(health as f64),
            _ => None,
        },
        _ => None,
    }
}

/// The parameters of a `DamageReceived` on `target` in `message`.
fn received_by(message: &RawMessage, target: u64) -> Option<Vec<Param>> {
    (message.type_id == wire::WorldNetEvent::TYPE_ID).then_some(())?;
    let (at, name, params) = server_event(message);
    (at == target && name == "DamageReceived").then_some(params)
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_revenant`. A level 5 puppet of the install's Revenant, listed since spirittank step
/// RV7, with its spear, by faes that neither die nor walk, watched by a client, its health
/// regeneration off. Spirit Spears on for 1.2 s at a fae 3 blocks ahead: the fae takes 3 hits or
/// more, the Revenant's own drain landings, told in the effect form naming it, take 3 % of its
/// most and then 4 % each, three of its four effects are told, the slow among them, and the off
/// press ends them. Its stabs then hit a fae, put the debuff on it and heal the Revenant after its
/// hits; Bulwark Bash taunts two faes, and a second Bash at once is refused, cancelled to its
/// client alone, and strikes nothing. Spirit Storm, once the switch's 30 s have run, 4 blocks from
/// two faes with a third 6 blocks off: the third told coming in, a blast born at the head's
/// height, the first delayed hit on a fae beside it, in the effect form, 1.9 to 2.5 s on, and a
/// cost of 15 %. The watcher sees each begin and none of the passive's
/// three worn effects. Health is read as shares of the most alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_revenant_drains_for_its_spears_heals_by_its_stab_taunts_and_storms() {
    use std::sync::Arc;
    use trove_admin::{GearGrantParams, LevelSetParams, MobName, PrefabPath};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const RV: &str = "abilities/spirittank";
    // A fae's walk in the data (tuning.yaml), which the test turns down.
    const WALK: f32 = 2.04;
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut content = Arc::unwrap_or_clone(content);
    // Faes that neither die nor walk, and hurt little.
    let mobs = include_str!("../../../data/mobs.yaml");
    let mobs = mobs.replace("  health: 1100 ", "  health: 1000000000 ");
    let mobs = mobs.replace("    8: 68.0 ", "    8: 0.01 ");
    let tuning = include_str!("../../../data/tuning.yaml");
    let tuning = tuning.replace("mob_hit_share: 0.03 ", "mob_hit_share: 0.001 ");
    let tuning = tuning.replace(&format!("walk_speed: {WALK} "), "walk_speed: 0.0003 ");
    let (biomes, traps) = (
        include_str!("../../../data/biomes.yaml"),
        include_str!("../../../data/traps.yaml"),
    );
    content.data = Arc::new(trove_world::data::Data::parse(&mobs, biomes, &tuning, traps).unwrap());
    let content = Arc::new(content);
    // No regeneration, so that a told health that rises is a heal.
    let mut base = BaseStats::of(trove_world::data::Data::builtin());
    base.0[trove_world::stats::HEALTH_REGEN] = 0.0;
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let players = players.with_world(&content);
    // Main's swing of the stab at attack speed 1, beside the goldens' 0.73 s apart (the design's
    // RV7 print).
    let (_, stab) = players
        .swing_set(&format!("{RV}/basic_melee"))
        .expect("the stab's swing is read");
    for variant in &stab.variants {
        eprintln!(
            "the stab's swing: {} s, the next swing at {} s, hits at {:?}, at attack speed {}",
            variant.duration,
            variant.next_at,
            variant.hits.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
            variant.at_attack_speed
        );
    }
    let knight = 0;
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(
            troved::HubEntry::synthetic_with(players, Some(knight)).unwrap(),
        )),
        mobs: Some(Arc::new(MobCatalog::of(&content.prefabs, &content.data))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let puppet = add(&harness, account, true).await;
    let me = puppet.entity;
    let owner = AccountRef::Id(AccountId(account));
    let level = Request::LevelSet(LevelSetParams {
        account: owner.clone(),
        level: 5,
        class: Some(ClassName::new("spirittank").unwrap()),
    });
    let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    let ability = |name: &str| PuppetAction::Ability {
        path: Some(PrefabPath::new(format!("{RV}/{name}")).unwrap()),
        aim: None,
    };
    let teleport = |[x, y, z]: [f32; 3]| PuppetAction::Teleport { x, y, z };
    let face = |yaw_degrees: f32| PuppetAction::Face { yaw_degrees };
    let held = |log: &[RawMessage], holder, name: &str| {
        let path = format!("{RV}/{name}");
        (0..3).find_map(|map| Some((map, added_to(log, holder, map, &path)?)))
    };
    let begun = |log: &[RawMessage]| {
        let event = |m: &&RawMessage| m.type_id == wire::WorldNetEvent::TYPE_ID;
        let mut events = log.iter().filter(event).map(server_event);
        events.any(|(who, name, _)| who == me && name == "BeginInteraction")
    };
    // Where in `log` the puppet hits `fae`; whether `m` is such a hit in the effect form, which
    // names no holder.
    let hits_on = |log: &[RawMessage], fae: u64| -> Vec<usize> {
        let mine = |params: &Vec<Param>| params.get(1) == Some(&Param::Int64(me as i64));
        let hits = log.iter().map(|m| received_by(m, fae).filter(mine));
        hits.enumerate()
            .filter_map(|(at, hit)| hit.map(|_| at))
            .collect()
    };
    let effect_hit = |m: &RawMessage, fae: u64| {
        received_by(m, fae).is_some_and(|params| {
            params.get(1) == Some(&Param::Int64(me as i64))
                && params.get(2) == Some(&Param::Int64(0))
        })
    };
    // The share of `most` each of the puppet's landings on itself took, told naming it as their
    // holder, in `log` from `from` on, each from the health told before it (`most` before any).
    let own_landings = |log: &[RawMessage], from: usize, most: f64| -> Vec<f64> {
        let (mut before, mut last, mut taken) = (most, most, Vec::new());
        for (at, message) in log.iter().enumerate() {
            if let Some(health) = health_of(message, me) {
                (before, last) = (last, health);
            }
            let named = received_by(message, me)
                .is_some_and(|params| params.get(2) == Some(&Param::Int64(me as i64)));
            if named && at >= from {
                taken.push((before - last) * 100.0 / most);
            }
        }
        taken
    };
    // Whether `log` tells, from `from` on, a heal of the puppet after its first hit on `fae`:
    // a told health above the one before it.
    let healed_after = |log: &[RawMessage], from: usize, fae: u64| {
        let Some(&first) = hits_on(&log[from..], fae).first() else {
            return false;
        };
        let mut last = None;
        for (at, message) in log.iter().enumerate() {
            let Some(health) = health_of(message, me) else {
                continue;
            };
            let heal = message.type_id == wire::WorldNetEvent::TYPE_ID;
            if heal && at > from + first && last.is_some_and(|last| health > last) {
                return true;
            }
            last = Some(health);
        }
        false
    };
    let world = &mut player.world;
    let mut watched = Watched::default();

    // The switch, the spear on, 24 blocks off the watcher; two faes there, a third 10 blocks on.
    let class = ClassName::new("spirittank").unwrap();
    act(&harness, puppet.id, PuppetAction::Class { class }).await;
    let switched = std::time::Instant::now();
    let spear = PrefabPath::new("equipment/starterweapon_spirittank").unwrap();
    let grant = Request::GearGrant(GearGrantParams {
        account: owner,
        prefab: Some(spear.clone()),
        item_type: None,
        rarity: Some(0),
        level: Some(0),
        stats: Vec::new(),
        style: None,
        unchecked: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
    let equipped = act(&harness, puppet.id, PuppetAction::Equip { prefab: spear }).await;
    assert_eq!(equipped.note.as_deref(), Some("equipped"));
    let [x, y, z] = status(&harness, puppet.id).await.position;
    let faes = |count| PuppetAction::Spawn {
        mob: MobName::new("fae").unwrap(),
        count,
    };
    act(&harness, puppet.id, teleport([x + 24.0, y, z])).await;
    act(&harness, puppet.id, faes(2)).await;
    act(&harness, puppet.id, teleport([x + 24.0, y, z + 10.0])).await;
    act(&harness, puppet.id, faes(1)).await;
    watched.read_for(world, Duration::from_millis(300)).await;
    let mut faes = status(&harness, puppet.id).await.mobs;
    assert_eq!(faes.len(), 3);
    faes.sort_by(|a, b| a.position[2].total_cmp(&b.position[2]));
    let (one, two, far) = (faes[0].clone(), faes[1].clone(), faes[2].clone());
    let [fx, fy, fz] = one.position;

    // Spirit Spears, once the switch's 4 s have run, 3 blocks from the first fae facing it: on
    // for 1.2 s, then off.
    let wait = Duration::from_millis(4_500).saturating_sub(switched.elapsed());
    watched.read_for(world, wait).await;
    act(&harness, puppet.id, teleport([fx - 3.0, fy, fz])).await;
    act(&harness, puppet.id, face(90.0)).await;
    let from = watched.log.len();
    act(&harness, puppet.id, ability("active_spears")).await;
    watched.read_for(world, Duration::from_millis(1_200)).await;
    act(&harness, puppet.id, ability("active_spears")).await;
    let four = [
        "active_spears_periodic_npc",
        "active_spears_damage_player_spawner",
        "active_spears_stat_mods",
        "active_spears_nullify_knockback",
    ];
    let told: Vec<(&str, u64, u64)> = (four.iter())
        .filter_map(|name| {
            let (map, id) = held(&watched.log[from..], me, name)?;
            Some((*name, map, id))
        })
        .collect();
    let names: Vec<&str> = told.iter().map(|told| told.0).collect();
    eprintln!("the Spears' effects told: {names:?}");
    // All but the damage spawner, which no one is told of.
    let untold = "active_spears_damage_player_spawner";
    let want = four.into_iter().filter(|name| *name != untold);
    assert!(names.iter().copied().eq(want), "{names:?}");
    watched
        .until(world, from, |log| {
            let ended = told
                .iter()
                .all(|(_, map, id)| removed_from(log, me, *map, *id));
            ended.then_some(())
        })
        .await;
    let spears = &watched.log[from..];
    assert!(begun(spears));
    let struck = hits_on(spears, one.entity).len();
    assert!(struck >= 3, "{struck} hits");
    // Its most health: its last told health over the share the puppet holds, once neither moves.
    let share = async || {
        status(&harness, puppet.id)
            .await
            .health_percent
            .expect("a share")
    };
    let deadline = std::time::Instant::now() + TIMEOUT;
    let most = loop {
        let first = share().await;
        let before = watched.log.len();
        watched.read_for(world, Duration::from_millis(300)).await;
        let quiet = watched.log[before..]
            .iter()
            .all(|m| health_of(m, me).is_none());
        let again = share().await;
        let last = watched.log.iter().rev().find_map(|m| health_of(m, me));
        if let Some(last) = last.filter(|_| quiet && first == again && first < 100.0) {
            break last * 100.0 / f64::from(first);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the health never stood still"
        );
    };
    let drained = own_landings(&watched.log, from, most);
    eprintln!("the Spears' drain landings, in % of the most: {drained:?}");
    assert!(drained.len() >= 3, "{drained:?}");
    assert!((drained[0] - 3.0).abs() <= 0.5, "{drained:?}");
    assert!(
        drained[1..].iter().all(|taken| (taken - 4.0).abs() <= 0.5),
        "{drained:?}"
    );

    // The stab, clicked for 2 s at the first fae 1.5 blocks ahead: its hits, its debuff on the
    // fae, and a heal told after them.
    act(&harness, puppet.id, teleport([fx - 1.5, fy, fz])).await;
    let from = watched.log.len();
    for _ in 0..4 {
        act(&harness, puppet.id, ability("basic_melee")).await;
        watched.read_for(world, Duration::from_millis(500)).await;
    }
    watched
        .until(world, from, |log| {
            let debuffed = held(log, one.entity, "passive_effect_melee_debuff_mod");
            debuffed.filter(|_| begun(log))
        })
        .await;
    assert!(!hits_on(&watched.log[from..], one.entity).is_empty());
    let log = &watched.log;
    assert!(
        healed_after(log, from, one.entity),
        "no heal after the stab's hits"
    );

    // Bulwark Bash, 1.5 blocks back from between the two faes: both taunted; a second at once,
    // cooling its 5 s, is refused: its client is told the cancel, the watcher no begin, and it
    // strikes nothing.
    let [tx, _, tz] = two.position;
    let between = [(fx + tx) * 0.5 - 1.5, fy, (fz + tz) * 0.5];
    act(&harness, puppet.id, teleport(between)).await;
    let from = watched.log.len();
    act(&harness, puppet.id, ability("active_smash")).await;
    watched
        .until(world, from, |log| {
            let taunted = |fae: u64| held(log, fae, "active_smash_aggro").is_some();
            (taunted(one.entity) && taunted(two.entity) && begun(log)).then_some(())
        })
        .await;
    let bashed = std::time::Instant::now();
    let cancels = async || {
        let (status, name) = (status(&harness, puppet.id).await, "CancelInteractionRPC");
        let told = status.received.iter().find(|m| m.name == name);
        told.map_or(0, |told| told.count)
    };
    let (from, cancelled) = (watched.log.len(), cancels().await);
    act(&harness, puppet.id, ability("active_smash")).await;
    watched.read_for(world, Duration::from_millis(1_500)).await;
    let again = &watched.log[from..];
    let struck = hits_on(again, one.entity).len() + hits_on(again, two.entity).len();
    assert_eq!(struck, 0);
    assert!(!begun(again), "the refused Bash was relayed");
    let cancelled = cancels().await > cancelled;
    assert!(cancelled, "the refused Bash was not cancelled");

    // Spirit Storm, once the switch's 30 s have run and the Bash's leech has gone, 4 blocks past
    // the second fae towards the third, 6 blocks off, out of the faes' reach and pressed once a
    // hit window of their last swings has closed, so that none takes its cost (`hit_window_ms`):
    // the third told coming in faster than a fae walks, a blast born at the head's height, the
    // first delayed hit on a fae beside it 1.9 to 2.5 s on, and 15 % of the most taken.
    let wait = Duration::from_millis(30_500).saturating_sub(switched.elapsed());
    let wait = wait.max(Duration::from_millis(1_500).saturating_sub(bashed.elapsed()));
    watched.read_for(world, wait).await;
    let here = [tx, fy, tz + 4.0];
    act(&harness, puppet.id, teleport(here)).await;
    act(&harness, puppet.id, face(0.0)).await;
    watched.read_for(world, Duration::from_millis(400)).await;
    let feet = status(&harness, puppet.id).await.position[1];
    let from = watched.log.len();
    act(&harness, puppet.id, ability("ultimate_spirit_storm")).await;
    let pressed = std::time::Instant::now();
    let storm = format!("{RV}/ultimate_spirit_storm_projectile");
    let blast = |log: &[RawMessage]| {
        let mut shown = log.iter().filter_map(reading::parse_object_spawn);
        shown.find(|shown| shown.asset_path.as_deref() == Some(storm.as_str()))
    };
    let [ox, _, oz] = far.position;
    let pulled = |log: &[RawMessage]| {
        let event = |m: &&RawMessage| m.type_id == wire::WorldNetEvent::TYPE_ID;
        log.iter()
            .filter(event)
            .map(server_event)
            .any(|(who, name, params)| {
                let [Param::Vec3f([vx, _, vz])] = params[..] else {
                    return false;
                };
                let towards = vx * (here[0] - ox) + vz * (here[2] - oz) > 0.0;
                who == far.entity && name == "SetVelocity" && vx.hypot(vz) > WALK && towards
            })
    };
    let delayed = |log: &[RawMessage]| {
        log.iter()
            .position(|m| effect_hit(m, one.entity) || effect_hit(m, two.entity))
    };
    let first = watched
        .until(world, from, |log| {
            let paid = !own_landings(log, 0, 1.0).is_empty();
            let seen = blast(log).is_some() && pulled(log) && paid && begun(log);
            seen.then(|| delayed(log)).flatten()
        })
        .await;
    let after = watched.at[from + first].saturating_duration_since(pressed);
    assert!(
        (Duration::from_millis(1_900)..=Duration::from_millis(2_500)).contains(&after),
        "{after:?}"
    );
    let born = blast(&watched.log[from..]).and_then(|shown| shown.position);
    let up = born.expect("the blast's place")[1] - feet;
    eprintln!("the first blast born {up} above the feet");
    assert!((0.9..0.99).contains(&up), "{up}");
    let paid = own_landings(&watched.log, from, most);
    assert!((paid[0] - 15.0).abs() <= 0.5, "{paid:?}");

    // The watcher was told none of the passive's three worn effects.
    let worn = [
        "passive_effect_spawner_on_deathsave",
        "passive_effect_spawner_on_armor",
        "passive_effect_show_cooldown",
    ];
    for name in worn {
        assert!(held(&watched.log, me, name).is_none(), "{name}");
    }
}

/// A loot cube a spawn in `message` shows: its entity, its item's prefab and its owner.
fn cube_of(message: &RawMessage) -> Option<(u64, String, u64)> {
    use trove_content::binfab::{self, Value};
    (message.type_id == wire::WorldSpawnEntity::TYPE_ID).then_some(())?;
    let blob = message.field(1)?.value.as_bytes()?;
    (blob.first() == Some(&troved::protocol::LOOT_KIND_BYTE)).then_some(())?;
    let entity = binfab::parse_entity(blob).ok()?;
    let own = binfab::parse_sections(entity.component(0x00)?);
    let s1 = own.sections.get(1)?;
    let Some(Value::Fixed64(owner)) = s1.get(2) else {
        return None;
    };
    Some((
        u64::try_from(entity.id).ok()?,
        s1.str(5)?.to_owned(),
        *owner,
    ))
}

/// Where the loot cube a spawn in `message` shows stands.
fn cube_at(message: &RawMessage) -> Option<[f32; 3]> {
    use trove_entity::{EntityView, Val};
    cube_of(message)?;
    let view = EntityView::parse_lenient(message.field(1)?.value.as_bytes()?).ok()?;
    let Val::Floats(at) = view.component(0x2e)?.field(0)? else {
        return None;
    };
    at.try_into().ok()
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_candy_barbarian`. A level 5 puppet of the install's Candy Barbarian, listed since
/// candybarbarian step CB5, with its axe, 8 blocks off a watching client in play, by faes that
/// neither die nor walk and hit for 1 % of the most health, its health regeneration off and its
/// energy full again at once, so that each spend tells the maximum less its cost. Sugar Crash at
/// a pack 6 blocks off: the watcher told its leap's velocity, a Sour Candy of its own for each fae
/// the landing hits (one more if a fae's hit lands in that tick), and its buff for about 4 s. Gum
/// Drop, standing in the pack: Sour Candies of its own, never two within 1 s. Vanilla Swirlwind
/// between a fae ahead and one behind: both hit, a Sweet Candy of its own for each, none the
/// watcher's, each picked about 0.53 s on and healing 10 % of the most. Eis-Crom Cone at the pack
/// once the switch's 35 s have run: 8 Sweet and 1 Sour Candy of its own and 4 and 1 the
/// watcher's, and a second at once refused. The three spend 35, 55 and 40 of the same maximum. A
/// second puppet with a Scoop n' Gloop socketed leaps straight up 5 blocks from a fae: told 15 up
/// and nothing sideways, the fae told coming in faster than it walks while it flies, and snared
/// at the landing. The watcher sees none of Gum Drop's trigger. Health is read as shares of the
/// most alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_candy_barbarian_spins_crashes_and_cones_for_candies_and_scoops_a_pack() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use trove_admin::{GearGrantParams, LevelSetParams, MobName, PrefabPath};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const CB: &str = "abilities/candybarbarian";
    // A fae's walk in the data (tuning.yaml), which the test turns down.
    const WALK: f32 = 2.04;
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut content = Arc::unwrap_or_clone(content);
    // Faes that neither die nor walk, and hit for 3 % of the most: of three standing 2 apart, one
    // or two reach the puppet by their swings' shapes (the glitches step ML1).
    let mobs = include_str!("../../../data/mobs.yaml");
    let mobs = mobs.replace("  health: 1100 ", "  health: 1000000000 ");
    let mobs = mobs.replace("    8: 68.0 ", "    8: 0.01 ");
    let tuning = include_str!("../../../data/tuning.yaml");
    let tuning = tuning.replace(&format!("walk_speed: {WALK} "), "walk_speed: 0.0003 ");
    let (biomes, traps) = (
        include_str!("../../../data/biomes.yaml"),
        include_str!("../../../data/traps.yaml"),
    );
    content.data = Arc::new(trove_world::data::Data::parse(&mobs, biomes, &tuning, traps).unwrap());
    let content = Arc::new(content);
    // No health regeneration, so that a told health that rises is a heal, and the energy full
    // again at once, so that each spend tells the maximum less its cost.
    let mut base = BaseStats::of(trove_world::data::Data::builtin());
    base.0[trove_world::stats::HEALTH_REGEN] = 0.0;
    base.0[trove_world::stats::ENERGY_REGEN] = 5_000.0;
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let players = players.with_world(&content);
    // The second puppet's account, Scoop n' Gloop in the Candy Barbarian's first gem slot.
    let gemmed = Arc::new(AtomicU64::new(0));
    let id_of = Arc::clone(&gemmed);
    let prepare = move |store: &mut trove_store::Store| {
        let admin = trove_store::Actor::Admin { uid: 0, pid: 1 };
        let glyph = FRIEND_ACCOUNT.to_string();
        let allowed = store.accounts().allow(admin, &glyph, Some("Gemmed"));
        let id = allowed.unwrap().id;
        store.import().skip(admin, id).unwrap();
        let gem = trove_store::ItemRow {
            container: trove_world::inventory::ContainerKind::Gems.index(),
            slot: 5 << 16,
            prefab: "item/gem/large/blue_candybarbarian_swap_t110".into(),
            count: 1,
            data: None,
        };
        store.items().write(id, &[gem], &[]).unwrap();
        id_of.store(id.0 as u64, Ordering::SeqCst);
    };
    let knight = 0;
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(
            troved::HubEntry::synthetic_with(players, Some(knight)).unwrap(),
        )),
        mobs: Some(Arc::new(MobCatalog::of(&content.prefabs, &content.data))),
        world_content: Some(content),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let gemmed = gemmed.load(Ordering::SeqCst);
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let watcher = player.entity;
    let class = || PuppetAction::Class {
        class: ClassName::new("candybarbarian").unwrap(),
    };
    let level = async |account: u64| {
        let level = Request::LevelSet(LevelSetParams {
            account: AccountRef::Id(AccountId(account)),
            level: 5,
            class: Some(ClassName::new("candybarbarian").unwrap()),
        });
        let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
    };
    let ability = |name: &str, aim: Option<[f32; 3]>| PuppetAction::Ability {
        path: Some(PrefabPath::new(format!("{CB}/{name}")).unwrap()),
        aim,
    };
    let teleport = |[x, y, z]: [f32; 3]| PuppetAction::Teleport { x, y, z };
    let face = |from: [f32; 3], to: [f32; 3]| PuppetAction::Face {
        yaw_degrees: (to[0] - from[0]).atan2(to[2] - from[2]).to_degrees(),
    };
    let gem = add(&harness, gemmed, true).await;
    level(gemmed).await;
    act(&harness, gem.id, class()).await;
    let puppet = add(&harness, account, true).await;
    let me = puppet.entity;
    level(account).await;
    act(&harness, puppet.id, class()).await;
    let switched = std::time::Instant::now();
    let axe = PrefabPath::new("equipment/starterweapon_candybarbarian").unwrap();
    let grant = Request::GearGrant(GearGrantParams {
        account: AccountRef::Id(AccountId(account)),
        prefab: Some(axe.clone()),
        item_type: None,
        rarity: Some(0),
        level: Some(0),
        stats: Vec::new(),
        style: None,
        unchecked: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&grant).await.unwrap();
    let equipped = act(&harness, puppet.id, PuppetAction::Equip { prefab: axe }).await;
    assert_eq!(equipped.note.as_deref(), Some("equipped"));
    let held = |log: &[RawMessage], holder, name: &str| {
        let path = format!("{CB}/{name}");
        (0..3).find_map(|map| Some((map, added_to(log, holder, map, &path)?)))
    };
    // The cubes of `item` in `log` owned by `owner`, with where in `log` each came.
    let cubes = |log: &[RawMessage], item: &str, owner: u64| -> Vec<(usize, u64)> {
        let mine = |(id, path, own): (u64, String, u64)| {
            (own == owner && path.ends_with(&format!("/{item}"))).then_some(id)
        };
        let found = log.iter().map(|m| cube_of(m).and_then(mine));
        (found.enumerate())
            .filter_map(|(at, id)| Some((at, id?)))
            .collect()
    };
    // Where in `log` the entry `(map, id)` is added to `holder`, or removed.
    let changed = |log: &[RawMessage], holder, (map, id): (u64, u64), added: bool| {
        log.iter().position(|m| {
            effects_of(m, holder, map).is_some_and(|patch| match added {
                true => patch.entries.iter().any(|entry| entry.0 == id),
                false => patch.removed.contains(&id),
            })
        })
    };
    // Where in `log` the puppet `who` hits `fae`.
    let hits_on = |log: &[RawMessage], who: u64, fae: u64| -> Vec<usize> {
        let mine = |params: &Vec<Param>| params.get(1) == Some(&Param::Int64(who as i64));
        let hits = log.iter().map(|m| received_by(m, fae).filter(mine));
        (hits.enumerate())
            .filter_map(|(at, hit)| hit.map(|_| at))
            .collect()
    };
    // The leap velocity `log` tells of `who`.
    let leapt = |log: &[RawMessage], who: u64| {
        log.iter().find_map(|m| {
            (m.type_id == wire::WorldNetEvent::TYPE_ID).then_some(())?;
            let (at, name, params) = server_event(m);
            let rpc = params.get(1).and_then(Param::as_text);
            (at == who && name == "ReceiveItemRPC" && rpc == Some(b"SetLeapVelocity"))
                .then_some(())?;
            let payload = params.get(3)?.as_text()?;
            let payload = payload.strip_suffix(&[0]).unwrap_or(payload);
            match troved::world::net_event::parse_params(payload).ok()?[..] {
                [Param::Vec3f(velocity)] => Some(velocity),
                _ => None,
            }
        })
    };
    let energy_after = async |since: u64| {
        let deadline = std::time::Instant::now() + TIMEOUT;
        while energy_told(&harness, puppet.id).await <= since {
            assert!(std::time::Instant::now() < deadline, "no energy told");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        status(&harness, puppet.id).await.energy.expect("told")
    };
    let share = async || {
        let share = status(&harness, puppet.id).await.health_percent;
        share.expect("a share")
    };
    let world = &mut player.world;
    let mut watched = Watched::default();

    // The watcher, where the puppets came in, tells where it stands: its world is loaded, and it
    // is in play. 8 blocks off it a pack of three faes; a fae 12 blocks on, another 3 past it.
    let [x, y, z] = status(&harness, puppet.id).await.position;
    world.send(&movement_update(watcher, [x, y, z], 1.0)).await;
    let faes = |count| PuppetAction::Spawn {
        mob: MobName::new("fae").unwrap(),
        count,
    };
    for (at, count) in [(0.0, 3), (12.0, 1), (15.0, 1)] {
        act(&harness, puppet.id, teleport([x + 8.0, y, z + at])).await;
        act(&harness, puppet.id, faes(count)).await;
    }
    let quiet = [x + 8.0, y, z - 10.0];
    act(&harness, puppet.id, teleport(quiet)).await;
    watched.read_for(world, Duration::from_millis(300)).await;
    let mut seen = status(&harness, puppet.id).await.mobs;
    assert_eq!(seen.len(), 5);
    seen.sort_by(|a, b| a.position[2].total_cmp(&b.position[2]));
    let (pack, ahead, behind) = (&seen[..3], seen[3].clone(), seen[4].clone());
    let centre = [0, 1, 2].map(|k| pack.iter().map(|fae| fae.position[k]).sum::<f32>() / 3.0);

    // Sugar Crash, once the switch's 4 s have run, at the pack from 6 blocks off: the watcher
    // told the leap, a Sour Candy of the puppet's own for each fae its landing hits, the puppet
    // then off out of reach, holding the buff about 4 s.
    let wait = Duration::from_millis(4_500).saturating_sub(switched.elapsed());
    watched.read_for(world, wait).await;
    let start = [centre[0], centre[1], centre[2] - 6.0];
    act(&harness, puppet.id, teleport(start)).await;
    act(&harness, puppet.id, face(start, centre)).await;
    let (from, told) = (watched.log.len(), energy_told(&harness, puppet.id).await);
    act(&harness, puppet.id, ability("sugarcrash", Some(centre))).await;
    act(&harness, puppet.id, teleport(quiet)).await;
    let crashed = energy_after(told).await;
    let buff = watched
        .until(world, from, |log| held(log, me, "ragecandy_effect_buff"))
        .await;
    let crash = &watched.log[from..];
    assert!(leapt(crash, me).is_some(), "no leap velocity told");
    let struck: Vec<usize> = (pack.iter())
        .filter_map(|fae| hits_on(crash, me, fae.entity).first().copied())
        .collect();
    let landed = *struck.iter().min().expect("a fae hit at the landing");
    let candies = cubes(&crash[landed..], "ragecandy", me);
    let slam = watched.at[from + landed];
    let candies = (candies.iter())
        .filter(|(at, _)| watched.at[from + landed + at] <= slam + Duration::from_millis(300))
        .count();
    eprintln!(
        "Sugar Crash hit {} faes, {candies} Sour Candies",
        struck.len()
    );
    assert!((struck.len()..=struck.len() + 1).contains(&candies));
    let bought = from + changed(&watched.log[from..], me, buff, true).expect("the buff's add");
    let ended = watched
        .until(world, bought, |log| changed(log, me, buff, false))
        .await;
    let lasted = watched.at[bought + ended] - watched.at[bought];
    eprintln!("the Sour Candy's buff lasted {lasted:?}");
    assert!(
        (Duration::from_millis(3_500)..=Duration::from_millis(6_000)).contains(&lasted),
        "{lasted:?}"
    );

    // Gum Drop: in the pack for 10 s and until the puppet is down to three quarters, Sour
    // Candies of its own, none within 1 s of another.
    act(&harness, puppet.id, teleport(centre)).await;
    let (from, taken) = (
        watched.log.len(),
        status(&harness, puppet.id).await.hits_taken,
    );
    watched.read_for(world, Duration::from_secs(10)).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while share().await > 75.0 {
        assert!(std::time::Instant::now() < deadline, "{}", share().await);
        watched.read_for(world, Duration::from_millis(500)).await;
    }
    act(&harness, puppet.id, teleport(quiet)).await;
    let taken = status(&harness, puppet.id).await.hits_taken - taken;
    let drops: Vec<std::time::Instant> = (cubes(&watched.log[from..], "ragecandy", me).iter())
        .map(|(at, _)| watched.at[from + at])
        .collect();
    eprintln!(
        "Gum Drop: {} Sour Candies of {taken} hits taken",
        drops.len()
    );
    assert!(!drops.is_empty());
    let apart = drops.windows(2).map(|two| two[1] - two[0]);
    assert!(
        apart.clone().all(|gap| gap >= Duration::from_millis(900)),
        "{:?}",
        apart.collect::<Vec<_>>()
    );

    // Its most health: its last told health over the share the puppet holds, once neither moves.
    let deadline = std::time::Instant::now() + TIMEOUT;
    let most = loop {
        let first = share().await;
        let before = watched.log.len();
        watched.read_for(world, Duration::from_millis(300)).await;
        let quiet = (watched.log[before..].iter()).all(|m| health_of(m, me).is_none());
        let again = share().await;
        let last = watched.log.iter().rev().find_map(|m| health_of(m, me));
        if let Some(last) = last.filter(|_| quiet && first == again && first < 100.0) {
            break last * 100.0 / f64::from(first);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the health never stood still"
        );
    };

    // Vanilla Swirlwind between a fae ahead and one behind: both hit, 55 spent, a Sweet Candy of
    // the puppet's own each, none the watcher's, each picked about 0.53 s on and healing 10 %.
    let between = [0, 1, 2].map(|k| (ahead.position[k] + behind.position[k]) * 0.5);
    act(&harness, puppet.id, teleport(between)).await;
    act(&harness, puppet.id, face(between, ahead.position)).await;
    let (from, told) = (watched.log.len(), energy_told(&harness, puppet.id).await);
    act(&harness, puppet.id, ability("swirlwind", None)).await;
    assert_eq!(energy_after(told).await + 55, crashed + 35);
    watched.read_for(world, Duration::from_millis(1_500)).await;
    act(&harness, puppet.id, teleport(quiet)).await;
    let spin = &watched.log[from..];
    for fae in [&ahead, &behind] {
        assert!(!hits_on(spin, me, fae.entity).is_empty(), "{}", fae.entity);
    }
    let sweet = cubes(spin, "healthcandy", me);
    assert_eq!(sweet.len(), 2, "{sweet:?}");
    assert!(cubes(spin, "healthcandy", watcher).is_empty());
    for (born, cube) in &sweet {
        let picked = spin.iter().position(|m| {
            let update = wire::WorldEntityUpdate::from_raw(m).ok();
            update.is_some_and(|update| update.entity_or_container_id as u64 == *cube)
        });
        let picked = picked.expect("the candy picked");
        let after = watched.at[from + picked] - watched.at[from + born];
        assert!(
            (Duration::from_millis(350)..=Duration::from_millis(900)).contains(&after),
            "{after:?}"
        );
    }
    let told: Vec<f64> = spin.iter().filter_map(|m| health_of(m, me)).collect();
    // Each rise above a hit's 1 %, which the health bar and a hit told out of turn may show.
    let heals: Vec<f64> = (told.windows(2))
        .map(|two| (two[1] - two[0]) * 100.0 / most)
        .filter(|rise| *rise > 2.0)
        .collect();
    eprintln!("the Sweet Candies healed, in % of the most: {heals:?}");
    assert_eq!(heals.len(), 2, "{heals:?}");
    assert!(
        heals.iter().all(|heal| (heal - 10.0).abs() <= 1.1),
        "{heals:?}"
    );

    // Eis-Crom Cone at the pack, once the switch's 35 s have run, from out of the faes' reach:
    // 40 spent, 8 Sweet and 1 Sour Candy of the puppet's own and 4 and 1 the watcher's; a second
    // at once is refused: cancelled, and no cone falls.
    let wait = Duration::from_millis(35_500).saturating_sub(switched.elapsed());
    watched.read_for(world, wait).await;
    let off = [centre[0], centre[1], centre[2] - 4.5];
    act(&harness, puppet.id, teleport(off)).await;
    act(&harness, puppet.id, face(off, centre)).await;
    let (from, told) = (watched.log.len(), energy_told(&harness, puppet.id).await);
    act(&harness, puppet.id, ability("eiscromcone", Some(centre))).await;
    let coned = energy_after(told).await;
    let counts = |log: &[RawMessage]| {
        let count = |item, owner| cubes(log, item, owner).len();
        [
            count("healthcandy", me),
            count("ragecandy", me),
            count("healthcandy", watcher),
            count("ragecandy", watcher),
        ]
    };
    watched
        .until(world, from, |log| {
            (counts(log) == [8, 1, 4, 1]).then_some(())
        })
        .await;
    assert_eq!(coned + 40, crashed + 35);
    let cancels = async || {
        let (status, name) = (status(&harness, puppet.id).await, "CancelInteractionRPC");
        let told = status.received.iter().find(|m| m.name == name);
        told.map_or(0, |told| told.count)
    };
    let (again, cancelled) = (watched.log.len(), cancels().await);
    act(&harness, puppet.id, ability("eiscromcone", Some(centre))).await;
    watched.read_for(world, Duration::from_millis(1_500)).await;
    assert_eq!(counts(&watched.log[from..]), [8, 1, 4, 1]);
    let cone = format!("{CB}/eiscromcone_effect_cone");
    let mut shown = watched.log[again..]
        .iter()
        .filter_map(reading::parse_object_spawn);
    assert!(!shown.any(|shown| shown.asset_path.as_deref() == Some(cone.as_str())));
    assert!(
        cancels().await > cancelled,
        "the second cone was not cancelled"
    );

    // Scoop n' Gloop: the second puppet, 5 blocks from a fae, leaps straight up; the fae is told
    // coming in faster than it walks while it flies, and the landing snares it.
    let fae = status(&harness, puppet.id).await.mobs;
    let fae = (fae.iter())
        .find(|seen| seen.entity == pack[0].entity)
        .expect("seen")
        .clone();
    let [fx, fy, fz] = fae.position;
    let scoop = [fx, fy, fz - 5.0];
    act(&harness, gem.id, teleport(scoop)).await;
    act(&harness, gem.id, face(scoop, fae.position)).await;
    let from = watched.log.len();
    act(&harness, gem.id, ability("sugarcrash2", None)).await;
    let snare = watched
        .until(world, from, |log| {
            held(log, fae.entity, "sugarcrash2_effect_snare")
        })
        .await;
    let flight = &watched.log[from..];
    let [vx, vy, vz] = leapt(flight, gem.entity).expect("the leap told");
    eprintln!("Scoop n' Gloop's leap velocity {:?}", [vx, vy, vz]);
    assert!(vx.hypot(vz) <= 0.5 && (vy - 15.0).abs() <= 0.5);
    let snared = changed(flight, fae.entity, snare, true).expect("the snare's add");
    let event = |m: &&RawMessage| m.type_id == wire::WorldNetEvent::TYPE_ID;
    let mut events = flight[..snared].iter().filter(event).map(server_event);
    let pulled = events.any(|(who, name, params)| {
        let [Param::Vec3f([vx, _, vz])] = params[..] else {
            return false;
        };
        who == fae.entity && name == "SetVelocity" && vx.hypot(vz) > WALK && vz < 0.0
    });
    assert!(pulled, "the fae was not pulled in");

    // The watcher was told none of Gum Drop's trigger.
    let trigger = "passive_spawncandy_effect_spawner";
    assert!(held(&watched.log, me, trigger).is_none());
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_shadow_hunter`. Two level 5 puppets of the install's Shadow Hunter, listed since
/// shadowhunter step SH5, by faes that neither die nor walk and hurt little, their energy full
/// again at once. A switch starts the cooldowns of the Seekers' picker and its five tiers from
/// level 1, Sun Snare's from 3 and Sacred Arrow's from 5, never `_01`'s or the basic's, and tells
/// the watcher the dodge trigger, the fuel's removal and VFX and the mark pulse (a known
/// difference), never the orb trigger. A pulse marks one of three faes. The basic at the marked
/// fae blows it up at most once each 0.75 s, each blast a whisper of the hunter's own, which fills
/// fuel 14. Shadow Seekers at fuel 2 or more: that many seekers, up to 5, born at the hunter in its
/// 45° fan, fuel 14 at 0, and as many blasts; a press at 0 is cancelled and brings none. A dodge
/// and another 3 s on: the speed buff ends 8 s after the second. Sun Snare by a fae alone: its mine
/// blows up within 1 s, stunning the fae about 2.25 s and marking it. Sacred Arrow from each hunter
/// at one fae: two damage over time copies (a puppet's held use shoots once). The mark's ×1.05
/// damage is not checked here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_shadow_hunter_marks_blasts_for_whispers_seeks_snares_and_stacks_arrows() {
    use std::sync::Arc;
    use std::time::Instant;
    use trove_admin::{LevelSetParams, MobName, PrefabPath};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    const SH: &str = "abilities/shadowhunter/revamp";
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut content = Arc::unwrap_or_clone(content);
    // Faes that neither die nor walk, and hurt little.
    let mobs = include_str!("../../../data/mobs.yaml");
    let mobs = mobs.replace("  health: 1100 ", "  health: 1000000000 ");
    let mobs = mobs.replace("    8: 68.0 ", "    8: 0.01 ");
    let tuning = include_str!("../../../data/tuning.yaml");
    let tuning = tuning.replace("mob_hit_share: 0.03 ", "mob_hit_share: 0.001 ");
    let tuning = tuning.replace("walk_speed: 2.04 ", "walk_speed: 0.0003 ");
    let (biomes, traps) = (
        include_str!("../../../data/biomes.yaml"),
        include_str!("../../../data/traps.yaml"),
    );
    content.data = Arc::new(trove_world::data::Data::parse(&mobs, biomes, &tuning, traps).unwrap());
    let content = Arc::new(content);
    let mut base = BaseStats::of(trove_world::data::Data::builtin());
    base.0[trove_world::stats::ENERGY_REGEN] = 5_000.0;
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let players = players.with_world(&content);
    // The switch's cooldowns by level, the class's wire number 7.
    let path = |name: &str| format!("{SH}/{name}");
    let names = "seeker_minion_fuelmanager seeker_npc_02 seeker_npc_03 seeker_npc_04 \
                 seeker_npc_05 seeker_npc_06 sun_snare sacred_shooter";
    let cooled: Vec<String> = names.split(' ').map(path).collect();
    for (level, count) in [(1, 6), (3, 7), (5, 8)] {
        let slots = players.switch_slots(7, level, &BTreeMap::new(), true);
        assert_eq!(slots, cooled[..count], "level {level}");
    }
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(
            troved::HubEntry::synthetic_with(players, Some(0)).unwrap(),
        )),
        mobs: Some(Arc::new(MobCatalog::of(&content.prefabs, &content.data))),
        world_content: Some(content),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let other = harness.allow_and_skip(FRIEND_ACCOUNT, "Second").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let watcher = player.entity;
    // A level 5 hunter of `account`.
    let hunter = async |account: u64| {
        let puppet = add(&harness, account, true).await;
        let class = ClassName::new("shadowhunter").unwrap();
        let level = Request::LevelSet(LevelSetParams {
            account: AccountRef::Id(AccountId(account)),
            level: 5,
            class: Some(class.clone()),
        });
        let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
        act(&harness, puppet.id, PuppetAction::Class { class }).await;
        puppet
    };
    let puppet = hunter(account).await;
    let second = hunter(other).await;
    // The second hunter's switch, the later: 46 s on, both Sacred Arrows have cooled.
    let switched = Instant::now();
    let me = puppet.entity;
    let press = async |puppet: u32, name: &str, aim: Option<[f32; 3]>| {
        let path = Some(PrefabPath::new(name).unwrap());
        act(&harness, puppet, PuppetAction::Ability { path, aim }).await
    };
    // `puppet` stands at `at`, facing `to`.
    let stand = async |puppet: u32, at: [f32; 3], to: [f32; 3]| {
        let [x, y, z] = at;
        act(&harness, puppet, PuppetAction::Teleport { x, y, z }).await;
        let yaw_degrees = (to[0] - x).atan2(to[2] - z).to_degrees();
        act(&harness, puppet, PuppetAction::Face { yaw_degrees }).await;
    };
    let held = |log: &[RawMessage], holder, name: &str| {
        (0..3).find_map(|map| Some((map, added_to(log, holder, map, &path(name))?)))
    };
    // The spawns in `log` whose prefab ends with `name`, with where in `log` each came.
    let born = |log: &[RawMessage], name: &str| -> Vec<(usize, reading::ShownObject)> {
        let shown = log.iter().map(reading::parse_object_spawn).enumerate();
        let named = |(at, shown): (usize, Option<reading::ShownObject>)| {
            let shown = shown?;
            let path = shown.asset_path.as_deref()?;
            path.ends_with(name).then_some((at, shown))
        };
        shown.filter_map(named).collect()
    };
    let whispers = |log: &[RawMessage], owner: u64| -> usize {
        let cubes = log.iter().filter_map(cube_of);
        (cubes.filter(|(_, item, own)| *own == owner && item.ends_with("/whispers"))).count()
    };
    // The fuel 14 each change of the hunter's in `log` tells.
    let fuels = |log: &[RawMessage]| -> Vec<f32> {
        let event = |m: &&RawMessage| m.type_id == wire::WorldNetEvent::TYPE_ID;
        let fuel = |(who, name, params): (u64, String, Vec<Param>)| match params[..] {
            [Param::Uint(14), _, Param::F32(new)] if who == me && name == "OnFuelChanged" => {
                Some(new)
            }
            _ => None,
        };
        let told = log.iter().filter(event).map(server_event);
        told.filter_map(fuel).collect()
    };
    let cancels = async || {
        let (status, name) = (status(&harness, puppet.id).await, "CancelInteractionRPC");
        let told = status.received.iter().find(|m| m.name == name);
        told.map_or(0, |told| told.count)
    };
    let world = &mut player.world;
    let mut watched = Watched::default();

    // The watcher, where the puppets came in, tells where it stands. Three faes 5 apart 8 blocks
    // off, a fourth 30 blocks off them; the second hunter far away.
    let [x, y, z] = status(&harness, puppet.id).await.position;
    world.send(&movement_update(watcher, [x, y, z], 1.0)).await;
    let fae = PuppetAction::Spawn {
        mob: MobName::new("fae").unwrap(),
        count: 1,
    };
    for at in [0.0, 5.0, 10.0, -30.0] {
        stand(puppet.id, [x + 8.0, y, z + at], [x, y, z]).await;
        act(&harness, puppet.id, fae.clone()).await;
    }
    stand(second.id, [x - 60.0, y, z], [x, y, z]).await;
    let pack_spot = [x + 3.0, y, z + 5.0];
    stand(puppet.id, pack_spot, [x + 8.0, y, z + 5.0]).await;
    watched.read_for(world, Duration::from_millis(300)).await;
    let mut faes = status(&harness, puppet.id).await.mobs;
    assert_eq!(faes.len(), 4);
    faes.sort_by(|a, b| a.position[2].total_cmp(&b.position[2]));
    let (lone, pack) = (faes[0].clone(), &faes[1..]);

    // The switch's worn effects as main tells them: the mark pulse's too, where the official tells
    // it to no one (the design's known difference 3.9 item 7); never the orb trigger.
    let worn = "dodge_combat_effects_spawner passive_whisper_fuel_removel \
                seeker_vfx_effect_manager passive_shadowwhispers_effect_aoe";
    for name in worn.split(' ') {
        watched.until(world, 0, |log| held(log, me, name)).await;
    }
    assert!(held(&watched.log, me, "passive_spawnwhispers_effect_spawner").is_none());

    // A pulse by the pack marks one fae, none other within 1 s of it.
    let mark = "passive_shadowwhispers_effect_spawner";
    let from = watched.log.len();
    let marked = |log: &[RawMessage]| -> Vec<(usize, u64)> {
        let at = |fae: &trove_admin::results::SeenMob| {
            let first = (0..log.len()).find(|&i| held(&log[i..=i], fae.entity, mark).is_some());
            first.map(|i| (i, fae.entity))
        };
        pack.iter().filter_map(at).collect()
    };
    let (first, target) = (watched.until(world, from, |log| marked(log).first().copied())).await;
    let pulsed = watched.at[from + first];
    watched.read_for(world, Duration::from_millis(1_000)).await;
    let near = |(at, _): &&(usize, u64)| watched.at[from + at] <= pulsed + Duration::from_secs(1);
    assert_eq!(marked(&watched.log[from..]).iter().filter(near).count(), 1);

    // The basic at the marked fae from 5 off, every 0.25 s for 3 s: blasts at least 0.75 s apart,
    // each a whisper of the hunter's own, none the watcher's, picked into fuel 14.
    let target = pack.iter().find(|fae| fae.entity == target).unwrap();
    let [fx, fy, fz] = target.position;
    let spot = [fx - 5.0, fy, fz];
    stand(puppet.id, spot, target.position).await;
    let from = watched.log.len();
    for _ in 0..12 {
        press(puppet.id, &path("basic_attack"), Some([fx, fy + 1.0, fz])).await;
        watched.read_for(world, Duration::from_millis(250)).await;
    }
    watched.read_for(world, Duration::from_millis(1_000)).await;
    let shot = &watched.log[from..];
    let blasts = born(shot, "shadowmark_basic_fast_explosion_explosion");
    let times: Vec<Instant> = blasts.iter().map(|(at, _)| watched.at[from + at]).collect();
    let gaps: Vec<Duration> = times.windows(2).map(|two| two[1] - two[0]).collect();
    eprintln!("{} mark blasts, apart by {gaps:?}", blasts.len());
    assert!(blasts.len() >= 3 && gaps.iter().all(|gap| *gap >= Duration::from_millis(700)));
    let orbs = whispers(shot, me);
    assert_eq!((orbs, whispers(shot, watcher)), (blasts.len(), 0));
    let picked = |log: &[RawMessage]| fuels(log).last().copied().filter(|f| *f == orbs as f32);
    let fuel = watched.until(world, from, picked).await;

    // Shadow Seekers: that many seekers, up to 5, at the hunter's feet in its 45° fan, fuel 14 at
    // 0, and as many blasts as they reach the faes; a press at 0 is cancelled and brings none.
    assert!(fuel >= 2.0, "orbs picked {fuel}");
    let count = (fuel as usize).min(5);
    let from = watched.log.len();
    press(puppet.id, &path("seeker_minion_fuelmanager"), None).await;
    let seekers = watched
        .until(world, from, |log| {
            let born = born(log, "seeker_minionspawn_minion");
            (born.len() == count && fuels(log).contains(&0.0)).then_some(born)
        })
        .await;
    let mut yaws = Vec::new();
    for (_, seeker) in &seekers {
        let [sx, _, sz] = seeker.position.expect("placed");
        assert!((sx - spot[0]).hypot(sz - spot[2]) <= 1.5, "{sx} {sz}");
        yaws.push(seeker.yaw.expect("turned").to_degrees());
    }
    yaws.sort_by(f32::total_cmp);
    eprintln!("{count} seekers facing {yaws:?}");
    let fan = yaws[count - 1] - yaws[0];
    assert!(count >= 2 && (fan - 45.0).abs() <= 2.0, "{yaws:?}");
    let exploded = |log: &[RawMessage]| born(log, "seeker_effect_explosion").len() == count;
    watched
        .until(world, from, |log| exploded(log).then_some(()))
        .await;
    let (again, cancelled) = (watched.log.len(), cancels().await);
    press(puppet.id, &path("seeker_minion_fuelmanager"), None).await;
    watched.read_for(world, Duration::from_millis(1_500)).await;
    assert!(born(&watched.log[again..], "seeker_minionspawn_minion").is_empty());
    assert!(
        cancels().await > cancelled,
        "the press at 0 is not cancelled"
    );

    // A dodge, and another 3 s on: the speed buff, which ends 8 s after the second.
    let from = watched.log.len();
    press(puppet.id, "ability_dodge", None).await;
    let buffed = |log: &[RawMessage]| held(log, me, "dodge_buff_speed_stats");
    let buff = watched.until(world, from, buffed).await;
    watched.read_for(world, Duration::from_secs(3)).await;
    press(puppet.id, "ability_dodge", None).await;
    let redodged = Instant::now();

    // Sun Snare by the lone fae, just after a pulse so that none marked it: the mine, its blast
    // within 1 s, the fae stunned about 2.25 s and marked.
    let phase = (pulsed.elapsed().as_millis() % 5_000) as u64;
    watched
        .read_for(world, Duration::from_millis(5_300 - phase))
        .await;
    let [lx, ly, lz] = lone.position;
    stand(puppet.id, [lx - 3.0, ly, lz], lone.position).await;
    let from = watched.log.len();
    press(puppet.id, &path("sun_snare"), Some(lone.position)).await;
    let snared = |log: &[RawMessage]| held(log, lone.entity, "sun_snare_effect_snare");
    let stun = watched.until(world, from, snared).await;
    let stunned = Instant::now();
    let log = &watched.log[from..];
    let first = |name: &str| born(log, name).first().expect(name).0;
    let (mine, blast) = (
        first("sun_snare_effect_mine"),
        first("sun_snare_effect_explosion"),
    );
    assert!(watched.at[from + blast] - watched.at[from + mine] <= Duration::from_secs(1));
    assert!(
        held(&log[blast..], lone.entity, mark).is_some(),
        "not marked"
    );
    let freed = |log: &[RawMessage]| removed_from(log, lone.entity, stun.0, stun.1).then_some(());
    watched.until(world, from, freed).await;
    let lasted = stunned.elapsed();
    eprintln!("the stun lasted {lasted:?}");
    assert!((Duration::from_millis(1_900)..=Duration::from_millis(2_800)).contains(&lasted));
    stand(puppet.id, pack_spot, pack[1].position).await;
    let ended = |log: &[RawMessage]| removed_from(log, me, buff.0, buff.1).then_some(());
    watched.until(world, 0, ended).await;
    let lasted = redodged.elapsed();
    eprintln!("the dodge buff ended {lasted:?} after the second dodge");
    assert!((Duration::from_millis(7_500)..=Duration::from_millis(9_000)).contains(&lasted));

    // Sacred Arrow, once the switch's 45 s have run, from each hunter at one fae, 5 and 9 off:
    // two copies of its damage over time.
    let wait = Duration::from_millis(46_000).saturating_sub(switched.elapsed());
    watched.read_for(world, wait).await;
    let [fx, fy, fz] = pack[0].position;
    let from = watched.log.len();
    for (hunter, off) in [(puppet.id, 5.0), (second.id, 9.0)] {
        stand(hunter, [fx - off, fy, fz], pack[0].position).await;
        press(hunter, &path("sacred_shooter"), Some([fx, fy + 1.0, fz])).await;
    }
    let copies = |log: &[RawMessage]| {
        let added = |i: usize| held(&log[i..=i], pack[0].entity, "sacred_bullet_damage");
        let ids: std::collections::BTreeSet<_> = (0..log.len()).filter_map(added).collect();
        (ids.len() == 2).then_some(())
    };
    watched.until(world, from, copies).await;
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_pirate_captain`. A level 5 puppet of the install's Pirate Captain, listed since
/// piratelord step PC6, by faes that neither die nor walk and hurt little, a client watching.
/// Pretend Pirate spends 65 of the full energy; its decoy pulls the faes, loses its health in
/// thirds and its 16 parts to their hits and blows up at its death, hitting them. The shotgun:
/// Doubloons of the captain's own, none the watcher's, 0.9 s apart at least, each picked for 10 %
/// of the most energy. First Mate: a turret whose birth hides the captain's slot 28 and puts on the
/// speed buff, whose bullets hit, and whose third Doubloon puts the 180 s tag on. A second, away
/// from the faes: the first goes at its birth, its inherited tier gives it fuel 3, one speed buff
/// and one tag held, and it stands 8 s past its last Doubloon, past its 10 s. Man o' War: shells
/// blowing up by the faes, each a Doubloon in its block's middle, a second at once refused. With
/// Razing Tide, once that turret has gone: First Mate's turret bursts at its birth, hitting a fae,
/// and the gem Man o' War fires its PvE blast alone, its PvP one alone once PvP is on. The watcher
/// is told the Doubloon's effects, as any effect's add.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_pirate_captain_lures_shoots_for_doubloons_feeds_its_turrets_and_bursts_them() {
    use std::sync::{Arc, Mutex};
    use std::time::Instant;
    use trove_admin::{LevelSetParams, MobName, PrefabPath, WorldName, WorldPvpParams, WorldRef};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut content = Arc::unwrap_or_clone(content);
    // Faes that neither die nor walk, and hurt little.
    let mobs = include_str!("../../../data/mobs.yaml");
    let mobs = mobs.replace("  health: 1100 ", "  health: 1000000000 ");
    let mobs = mobs.replace("    8: 68.0 ", "    8: 0.01 ");
    let tuning = include_str!("../../../data/tuning.yaml");
    let tuning = tuning.replace("mob_hit_share: 0.03 ", "mob_hit_share: 0.001 ");
    let tuning = tuning.replace("walk_speed: 2.04 ", "walk_speed: 0.0003 ");
    let (biomes, traps) = (
        include_str!("../../../data/biomes.yaml"),
        include_str!("../../../data/traps.yaml"),
    );
    content.data = Arc::new(trove_world::data::Data::parse(&mobs, biomes, &tuning, traps).unwrap());
    let content = Arc::new(content);
    let base = BaseStats::of(trove_world::data::Data::builtin());
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let players = players.with_world(&content);
    // Two accounts with a Razing Tide in the Pirate Captain's first gem slot.
    let gemmed = Arc::new(Mutex::new(Vec::new()));
    let ids_of = Arc::clone(&gemmed);
    let prepare = move |store: &mut trove_store::Store| {
        let admin = trove_store::Actor::Admin { uid: 0, pid: 1 };
        for glyph in [HIDDEN_ACCOUNT, 900_000_000_000_505] {
            let allowed = store
                .accounts()
                .allow(admin, &glyph.to_string(), Some("Gemmed"));
            let id = allowed.unwrap().id;
            store.import().skip(admin, id).unwrap();
            let gem = trove_store::ItemRow {
                container: trove_world::inventory::ContainerKind::Gems.index(),
                slot: 8 << 16,
                prefab: "item/gem/large/blue_piratelord_swap_t110".into(),
                count: 1,
                data: None,
            };
            store.items().write(id, &[gem], &[]).unwrap();
            ids_of.lock().unwrap().push(id.0 as u64);
        }
    };
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(
            troved::HubEntry::synthetic_with(players, Some(0)).unwrap(),
        )),
        mobs: Some(Arc::new(MobCatalog::of(&content.prefabs, &content.data))),
        world_content: Some(content),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let watcher = player.entity;
    // A level 5 captain of `account`.
    let captain = async |account: u64| {
        let puppet = add(&harness, account, true).await;
        let class = ClassName::new("piratelord").unwrap();
        let level = Request::LevelSet(LevelSetParams {
            account: AccountRef::Id(AccountId(account)),
            level: 5,
            class: Some(class.clone()),
        });
        let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
        act(&harness, puppet.id, PuppetAction::Class { class }).await;
        puppet.id
    };
    let puppet = captain(account).await;
    let gemmed: Vec<u64> = gemmed.lock().unwrap().clone();
    let (one, two) = (captain(gemmed[0]).await, captain(gemmed[1]).await);
    let switched = Instant::now();
    let me = status(&harness, puppet).await.entity;
    let path = |name: &str| format!("abilities/piratelord/{name}");
    let press = async |puppet: u32, name: &str, aim: Option<[f32; 3]>| {
        let path = Some(PrefabPath::new(path(name)).unwrap());
        act(&harness, puppet, PuppetAction::Ability { path, aim }).await
    };
    // `puppet` stands at `at`, facing `to`.
    let stand = async |puppet: u32, at: [f32; 3], to: [f32; 3]| {
        let [x, y, z] = at;
        act(&harness, puppet, PuppetAction::Teleport { x, y, z }).await;
        let yaw_degrees = (to[0] - x).atan2(to[2] - z).to_degrees();
        act(&harness, puppet, PuppetAction::Face { yaw_degrees }).await;
    };
    let held = |log: &[RawMessage], holder, name: &str| {
        (0..3).find_map(|map| Some((map, added_to(log, holder, map, &path(name))?)))
    };
    // The entries of `name` added to the captain in `log`.
    let copies = |log: &[RawMessage], name: &str| {
        let added = (0..log.len()).filter_map(|i| held(&log[i..=i], me, name));
        added.collect::<std::collections::BTreeSet<_>>().len()
    };
    // The spawns in `log` of `name`, with where in `log` each came.
    let born = |log: &[RawMessage], name: &str| -> Vec<(usize, reading::ShownObject)> {
        let named = |(at, shown): (usize, Option<reading::ShownObject>)| {
            let shown = shown.filter(|s| s.asset_path.as_deref() == Some(&path(name)))?;
            Some((at, shown))
        };
        (log.iter().map(reading::parse_object_spawn).enumerate())
            .filter_map(named)
            .collect()
    };
    let gone = |log: &[RawMessage], entity| {
        (log.iter()).position(|m| reading::parse_object_despawn(m) == Some(entity))
    };
    // The Doubloons of `owner` in `log`: where each came and where it was picked, if it was.
    let doubloons = |log: &[RawMessage], owner: u64| -> Vec<(usize, Option<usize>)> {
        let cubes = (log.iter().enumerate()).filter_map(|(at, m)| Some((at, cube_of(m)?)));
        let mine = cubes.filter(|(_, (_, item, own))| *own == owner && *item == path("doubloon"));
        let picked = |cube: u64| {
            log.iter().position(|m| {
                let update = wire::WorldEntityUpdate::from_raw(m).ok();
                update.is_some_and(|update| update.entity_or_container_id as u64 == cube)
            })
        };
        mine.map(|(at, (cube, ..))| (at, picked(cube))).collect()
    };
    let told = |log: &[RawMessage], who: u64, event: &str| -> Vec<Vec<Param>> {
        let events = log
            .iter()
            .filter(|m| m.type_id == wire::WorldNetEvent::TYPE_ID);
        let named =
            |(at, name, params): (u64, String, _)| (at == who && name == event).then_some(params);
        events.map(server_event).filter_map(named).collect()
    };
    // Where in `log` the captain's slot 28 flags are told.
    let hidden = |log: &[RawMessage]| {
        use trove_entity::UpdateView;
        log.iter().position(|m| {
            let update = wire::WorldEntityUpdate::from_raw(m).ok();
            let update = update.filter(|update| update.entity_or_container_id as u64 == me);
            let view = (update.as_ref()).and_then(|u| UpdateView::parse_lenient(&u.state).ok());
            let slots = view.and_then(|view| view.component(0x84)?.patch(0, 2));
            slots.is_some_and(|slots| slots.entries.iter().any(|(slot, _)| *slot == 28))
        })
    };
    let energy_after = async |since: u64| {
        let deadline = Instant::now() + TIMEOUT;
        while energy_told(&harness, puppet).await <= since {
            assert!(Instant::now() < deadline, "no energy told");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        status(&harness, puppet).await.energy.expect("told")
    };
    let world = &mut player.world;
    let mut watched = Watched::default();

    // The watcher tells where it stands. A pack of three faes 8 blocks off; the gemmed far away.
    let [x, y, z] = status(&harness, puppet).await.position;
    world.send(&movement_update(watcher, [x, y, z], 1.0)).await;
    stand(puppet, [x + 8.0, y, z], [x, y, z]).await;
    let fae = MobName::new("fae").unwrap();
    act(&harness, puppet, PuppetAction::Spawn { mob: fae, count: 3 }).await;
    stand(one, [x - 60.0, y, z], [x, y, z]).await;
    stand(two, [x - 70.0, y, z], [x, y, z]).await;
    stand(puppet, [x + 8.0, y, z - 10.0], [x + 8.0, y, z]).await;
    watched.read_for(world, Duration::from_millis(300)).await;
    // The puppets' parrots are shown as mobs too.
    let mut pack = status(&harness, puppet).await.mobs;
    pack.retain(|mob| (mob.asset_path.as_deref()).is_some_and(|path| path.starts_with("npc/")));
    assert_eq!(pack.len(), 3);
    let ids: Vec<u64> = pack.iter().map(|fae| fae.entity).collect();
    let struck = |m: &RawMessage| ids.iter().any(|&fae| received_by(m, fae).is_some());
    let hit = |log: &[RawMessage]| log.iter().position(struck);
    let centre = [0, 1, 2].map(|k| pack.iter().map(|fae| fae.position[k]).sum::<f32>() / 3.0);
    let off = |dz: f32| [centre[0], centre[1], centre[2] + dz];

    // Pretend Pirate into the pack once the switch's 4 s have run: 65 of the full energy spent;
    // the decoy loses its health in thirds and its 16 parts to the faes' hits, and its blast at
    // its death hits them.
    let wait = Duration::from_millis(4_500).saturating_sub(switched.elapsed());
    watched.read_for(world, wait).await;
    stand(puppet, off(-6.0), centre).await;
    let (from, since) = (watched.log.len(), energy_told(&harness, puppet).await);
    press(puppet, "pirate_dummy", Some(centre)).await;
    let spent = energy_after(since).await;
    // The switch leaves it full; nothing tells the class's most, which is above the base stats'.
    let most = f64::from(spent as i32 + 65);
    let blast = |log: &[RawMessage]| born(log, "pirate_dummy_effect_explosion").pop();
    let blast = watched.until(world, from, blast).await.0;
    let log = &watched.log[from..];
    let decoy = born(log, "pirate_dummy_effect_decoy")[0].1.entity;
    let mut healths: Vec<f64> = log.iter().filter_map(|m| health_of(m, decoy)).collect();
    healths.dedup();
    assert_eq!(healths, [2.0, 1.0, 0.0]);
    assert_eq!(told(log, decoy, "DetachPart").len(), 16);
    assert!(gone(log, decoy).is_some());
    watched.until(world, from + blast, hit).await;

    // The shotgun at a fae every 0.25 s for 3 s: Doubloons of the captain's own, none the
    // watcher's, 0.9 s apart at least, each picked for 10 % of the most energy.
    let fae = &pack[0];
    let at = [fae.position[0], fae.position[1], fae.position[2] - 2.5];
    stand(puppet, at, fae.position).await;
    let shoot = async |watched: &mut Watched, world: &mut Client, times: usize| {
        for _ in 0..times {
            press(puppet, "basic_melee", Some(fae.position)).await;
            watched.read_for(world, Duration::from_millis(250)).await;
        }
    };
    let shot_from = watched.log.len();
    shoot(&mut watched, world, 12).await;
    watched.read_for(world, Duration::from_millis(1_200)).await;
    let shot = &watched.log[shot_from..];
    let cubes = doubloons(shot, me);
    assert!(hit(shot).is_some() && !cubes.is_empty() && doubloons(shot, watcher).is_empty());
    let times: Vec<Instant> = cubes
        .iter()
        .map(|(at, _)| watched.at[shot_from + at])
        .collect();
    assert!(
        times
            .windows(2)
            .all(|two| two[1] - two[0] >= Duration::from_millis(900))
    );
    let picked = doubloons(&watched.log[from..], me);
    assert!(picked.iter().all(|cube| cube.1.is_some()));
    let now = f64::from(status(&harness, puppet).await.energy.expect("told") as i32);
    let count = picked.len() as f64;
    let want = (f64::from(spent as i32) + count * 0.1 * most).min(most);
    eprintln!(
        "{count} Doubloons: {:.1} % of the most energy",
        now * 100.0 / most
    );
    assert!(
        (now - want).abs() <= count + 1.0,
        "{:.1} %",
        want * 100.0 / most
    );

    // First Mate by the pack: a turret, the captain's slot 28 hidden and the speed buff on; its
    // bullets hit the faes; the shotgun until its third Doubloon puts the 180 s tag on.
    let speed = "cannon_effect_turret_onspawn_owner_statmod";
    let tag = "cannon_effect_turret_upgrade_tag_1";
    let from = watched.log.len();
    press(puppet, "cannon", Some(off(-1.5))).await;
    let turret = |log: &[RawMessage]| born(log, "cannon_effect_turret").pop();
    let (first_at, first) = watched.until(world, from, turret).await;
    watched.until(world, from, hidden).await;
    watched.until(world, from, |log| held(log, me, speed)).await;
    watched.read_for(world, Duration::from_millis(1_500)).await;
    let bullet = born(&watched.log[from..], "cannon_bullet")[0].0;
    assert!(hit(&watched.log[from + bullet..]).is_some());
    let deadline = Instant::now() + TIMEOUT;
    while held(&watched.log[from..], me, tag).is_none() {
        assert!(Instant::now() < deadline, "no tier tag");
        shoot(&mut watched, world, 1).await;
    }

    // A second First Mate 16 blocks from the faes: the first goes; the second's fuel reaches 3
    // by the tag; one speed buff and one tag held; the shotgun for 3.5 s, and it stands until 8 s
    // after its last Doubloon, past its 10 s.
    let far = off(-16.0);
    stand(puppet, off(-14.0), far).await;
    let second_from = watched.log.len();
    press(puppet, "cannon", Some(far)).await;
    let (second_at, second) = watched.until(world, second_from, turret).await;
    let (second_born, second) = (watched.at[second_from + second_at], second.entity);
    let three = |fuel: &Vec<Param>| fuel[0] == Param::Uint(4) && fuel[2] == Param::F32(3.0);
    let fuelled = |log: &[RawMessage]| {
        let fuel = told(log, second, "OnFuelChanged");
        fuel.iter().any(three).then_some(())
    };
    watched.until(world, second_from, fuelled).await;
    let went = gone(&watched.log[second_from..], first.entity).expect("the first goes");
    let went = watched.at[second_from + went];
    let apart = went.max(second_born) - went.min(second_born);
    assert!(apart < Duration::from_millis(100), "{apart:?}");
    assert!(second_born - watched.at[from + first_at] < Duration::from_secs(10));
    let since = &watched.log[from..];
    assert_eq!((copies(since, speed), copies(since, tag)), (1, 1));
    stand(puppet, at, fae.position).await;
    let fed_from = watched.log.len();
    shoot(&mut watched, world, 14).await;
    stand(puppet, off(-8.0), far).await;
    let done = |log: &[RawMessage]| gone(log, second);
    let ended = fed_from + watched.until(world, fed_from, done).await;
    let ended = watched.at[ended];
    let fed = doubloons(&watched.log[fed_from..], me);
    let last = fed
        .iter()
        .filter_map(|cube| cube.1)
        .max()
        .expect("one picked");
    let stood = ended - watched.at[fed_from + last];
    eprintln!("the second First Mate stood {stood:?} past its last Doubloon");
    assert!((Duration::from_millis(7_400)..=Duration::from_millis(8_700)).contains(&stood));
    assert!(ended - second_born > Duration::from_millis(10_300));

    // Man o' War once its 35 s have run: shells blowing up by the faes, a Doubloon each; a second
    // at once is refused.
    let wait = Duration::from_millis(35_500).saturating_sub(switched.elapsed());
    watched.read_for(world, wait).await;
    stand(puppet, off(-6.0), centre).await;
    let from = watched.log.len();
    press(puppet, "man_o_war", Some(off(-3.0))).await;
    let blasts =
        |log: &[RawMessage]| Some(born(log, "man_o_war_explosion")).filter(|b| b.len() >= 2);
    let shells = watched.until(world, from, blasts).await;
    let (mow_at, mow) = born(&watched.log[from..], "man_o_war_effect_turret")[0].clone();
    let (mow_born, mow) = (watched.at[from + mow_at], mow.entity);
    assert!(!born(&watched.log[from..], "man_o_war_projectile").is_empty());
    // Each blast's own Doubloon, in the middle of its block, after it; Plunderbuss's go to a fae's.
    let doubloon = |m: &RawMessage| {
        cube_of(m).is_some_and(|(_, item, own)| own == me && item == path("doubloon"))
    };
    let mut cubes: Vec<(usize, [f32; 3])> = (watched.log[from..].iter().enumerate())
        .filter(|(_, m)| doubloon(m))
        .filter_map(|(at, m)| Some((at, cube_at(m)?)))
        .collect();
    for (at, shell) in &shells {
        let [sx, sy, sz] = shell.position.expect("placed");
        let near = |fae: &trove_admin::results::SeenMob| {
            (fae.position[0] - sx).hypot(fae.position[2] - sz) < 3.0
        };
        assert!(pack.iter().any(near), "a shell at {sx} {sz}");
        let middle = [sx, sy, sz].map(|v| v.floor() + 0.5);
        let own = |(after, cube): &(usize, [f32; 3])| {
            *after >= *at && (0..3).all(|k| (cube[k] - middle[k]).abs() < 0.01)
        };
        let cube = cubes.iter().position(own);
        let cube = cube.unwrap_or_else(|| panic!("no Doubloon at {middle:?}: {cubes:?}"));
        cubes.remove(cube);
    }
    let again = watched.log.len();
    press(puppet, "man_o_war", Some(off(-3.0))).await;
    watched.read_for(world, Duration::from_millis(1_000)).await;
    assert!(born(&watched.log[again..], "man_o_war_effect_turret").is_empty());

    // Razing Tide, once the captain's Man o' War has gone: the first gemmed captain's First Mate
    // bursts at its birth, a fae hit after it and before its turret's first bullet, and its Man o'
    // War fires the PvE blast alone; with PvP on, the second's the PvP blast alone.
    let wait = Duration::from_millis(15_500).saturating_sub(mow_born.elapsed());
    watched.read_for(world, wait).await;
    assert!(gone(&watched.log[from..], mow).is_some());
    let spawned = "man_o_war_bomb_effect_turret_onspawn_spawnprefab";
    let pve = format!("{spawned}_explosion");
    let pvp = format!("{spawned}_pvp_explosion");
    let gem_throw = async |watched: &mut Watched, world: &mut Client, puppet, name, shown: &str| {
        stand(puppet, off(6.0), centre).await;
        let from = watched.log.len();
        press(puppet, name, Some(off(2.0))).await;
        let shows = |log: &[RawMessage]| born(log, shown).pop();
        watched.until(world, from, shows).await;
        watched.read_for(world, Duration::from_millis(500)).await;
        from
    };
    let burst = "cannon_bomb_effect_turret_onspawn_spawnprefab_explosion";
    let from = gem_throw(&mut watched, world, one, "cannon_bomb", burst).await;
    let lands = |log: &[RawMessage]| {
        let after = &log[born(log, burst)[0].0..];
        let bullets = born(after, "cannon_bullet");
        hit(&after[..bullets.first().map_or(after.len(), |shot| shot.0)])
    };
    watched.until(world, from, lands).await;
    let from = gem_throw(&mut watched, world, one, "man_o_war_bomb", &pve).await;
    assert!(born(&watched.log[from..], &pvp).is_empty());
    let pvp_on = Request::WorldPvp(WorldPvpParams {
        world: WorldRef::Name(WorldName::new("hub").unwrap()),
        enabled: true,
    });
    let _: serde_json::Value = harness.admin().await.call_as(&pvp_on).await.unwrap();
    let from = gem_throw(&mut watched, world, two, "man_o_war_bomb", &pvp).await;
    assert!(born(&watched.log[from..], &pve).is_empty());

    // The watcher is told the Doubloon's three effects on the captain, as any effect's add (the
    // official's UNKNOWN).
    let effects = "heal upgrade_turret_spawner upgrade_turret_lifetime_spawner";
    for name in effects
        .split(' ')
        .map(|name| format!("doubloon_effect_{name}"))
    {
        assert!(held(&watched.log, me, &name).is_some(), "{name}");
    }
}

/// Install-gated: `TROVE_INSTALL=<a 103-457 install> cargo test -p troved --test puppets
/// a_puppet_dino_tamer`. A level 5 puppet of the install's Dino Tamer, listed since its step DT7,
/// by faes that neither die nor walk and a spider that dies at a touch, a client watching. A
/// Clever Snare held full throws the large net, and a second from the same spot lands where the
/// first did, on the pack. Its darts hit a fae; the net roots the faes and puts its damage over
/// time on them, and a dart then restarts it; the spider dies in it and drops a meat of the
/// puppet's own, which is picked, one of a second Dino Tamer's within 20 blocks, and none the
/// watcher's. Dino Buddy, which the switch's 40 s still hold, is then taken: a dino comes and
/// bites a fae. Dino Mount, once those 40 s have run: the watcher told the form's set and its
/// 0x5C, the form's snare throws the large net at once, and the off press 2.5 s on brings back
/// the set and the bar. The second puppet has a Dino Time socketed: its bar holds the gem's mount
/// alone, whose 0x5C the watcher is told. The forms' 12 s and 24 s are read from the content,
/// since the add carries no duration.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_dino_tamer_nets_for_meat_calls_a_dino_and_rides_the_mount() {
    use std::sync::{Arc, Mutex};
    use std::time::Instant;
    use trove_admin::{LevelSetParams, MobName, PrefabPath};
    use troved::world::content::{BaseStats, MobCatalog, PlayerBuilder};
    let Some(root) = std::env::var_os("TROVE_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TROVE_INSTALL is not set; skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no Trove install at {}: skipped", root.display());
        return;
    }
    let install = trove_content::Install::open(&root).expect("the install opens");
    let content = troved::world::tables::from_install(&root).expect("the content loads");
    let mut content = Arc::unwrap_or_clone(content);
    // Faes that neither die nor walk and hurt little, and a spider of 1 health.
    let mobs = include_str!("../../../data/mobs.yaml");
    let mobs = mobs.replace("  health: 1100 ", "  health: 1000000000 ");
    let mobs = mobs.replace("    8: 68.0 ", "    8: 0.01 ");
    let mobs = mobs.replace("npc/spider_brown}", "npc/spider_brown, health: 1}");
    let tuning = include_str!("../../../data/tuning.yaml");
    let tuning = tuning.replace("mob_hit_share: 0.03 ", "mob_hit_share: 0.001 ");
    let tuning = tuning.replace("walk_speed: 2.04 ", "walk_speed: 0.0003 ");
    let (biomes, traps) = (
        include_str!("../../../data/biomes.yaml"),
        include_str!("../../../data/traps.yaml"),
    );
    content.data = Arc::new(trove_world::data::Data::parse(&mobs, biomes, &tuning, traps).unwrap());
    // The forms' 0x5C durations, read from the content: the add carries none.
    let time = |form| {
        let form = format!("abilities/dinotamer/dinomount_effect_spawn_{form}");
        let form = content.prefabs.get(form.as_str());
        form.and_then(|form| Some(form.effect.as_ref()?.base.duration))
    };
    let times = ["default", "dinotime"].map(time);
    assert_eq!(times, [Some(12.0), Some(24.0)]);
    let content = Arc::new(content);
    let base = BaseStats::of(trove_world::data::Data::builtin());
    let players = PlayerBuilder::load(&install, base).expect("the classes load");
    let players = players.with_world(&content);
    // An account with a Dino Time in the Dino Tamer's first gem slot.
    let gemmed = Arc::new(Mutex::new(0));
    let id_of = Arc::clone(&gemmed);
    let prepare = move |store: &mut trove_store::Store| {
        let admin = trove_store::Actor::Admin { uid: 0, pid: 1 };
        let glyph = HIDDEN_ACCOUNT.to_string();
        let id = store
            .accounts()
            .allow(admin, &glyph, Some("Gemmed"))
            .unwrap()
            .id;
        store.import().skip(admin, id).unwrap();
        let gem = trove_store::ItemRow {
            container: trove_world::inventory::ContainerKind::Gems.index(),
            slot: 14 << 16,
            prefab: "item/gem/large/blue_dinotamer_dinotime_t110".into(),
            count: 1,
            data: None,
        };
        store.items().write(id, &[gem], &[]).unwrap();
        *id_of.lock().unwrap() = id.0 as u64;
    };
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(
            troved::HubEntry::synthetic_with(players, Some(0)).unwrap(),
        )),
        mobs: Some(Arc::new(MobCatalog::of(&content.prefabs, &content.data))),
        world_content: Some(content),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLAYER, "Watcher").await;
    let account = harness.allow_and_skip(PUPPET_ACCOUNT, "Played").await;
    let mut player = enter(&harness, PLAYER, "watcher@example.invalid", 51).await;
    let watcher = player.entity;
    // A level 5 Dino Tamer of `account`.
    let tamer = async |account: u64| {
        let puppet = add(&harness, account, true).await;
        let class = ClassName::new("dinotamer").unwrap();
        let level = Request::LevelSet(LevelSetParams {
            account: AccountRef::Id(AccountId(account)),
            level: 5,
            class: Some(class.clone()),
        });
        let _: serde_json::Value = harness.admin().await.call_as(&level).await.unwrap();
        act(&harness, puppet.id, PuppetAction::Class { class }).await;
        puppet.id
    };
    let puppet = tamer(account).await;
    let gem_account = *gemmed.lock().unwrap();
    let gem = tamer(gem_account).await;
    let switched = Instant::now();
    let me = status(&harness, puppet).await.entity;
    let path = |name: &str| format!("abilities/dinotamer/{name}");
    // Whether `puppet` used `name`, aimed at `aim`: false when its bar holds no such item.
    let press = async |puppet: u32, name: &str, aim: Option<[f32; 3]>| {
        let path = Some(PrefabPath::new(path(name)).unwrap());
        let action = PuppetAction::Ability { path, aim };
        let request = Request::PuppetAct(PuppetActParams { puppet, action });
        harness.admin().await.call(&request).await.is_ok()
    };
    let stand = async |puppet: u32, [x, y, z]: [f32; 3]| {
        act(&harness, puppet, PuppetAction::Teleport { x, y, z }).await;
        act(&harness, puppet, PuppetAction::Face { yaw_degrees: 0.0 }).await;
    };
    let held = |log: &[RawMessage], holder, name: &str| {
        (0..3).find_map(|map| Some((map, added_to(log, holder, map, &path(name))?)))
    };
    // The spawns in `log` whose prefab ends with `name`, with where in `log` each came.
    let born = |log: &[RawMessage], name: &str| -> Vec<(usize, reading::ShownObject)> {
        let named = |(at, shown): (usize, Option<reading::ShownObject>)| {
            let shown =
                shown.filter(|s| (s.asset_path.as_deref()).is_some_and(|p| p.ends_with(name)))?;
            Some((at, shown))
        };
        (log.iter().map(reading::parse_object_spawn).enumerate())
            .filter_map(named)
            .collect()
    };
    let set = |m: &RawMessage| {
        let update = wire::WorldEntityUpdate::from_raw(m).ok()?;
        (update.entity_or_container_id as u64 == me).then_some(())?;
        let view = trove_entity::UpdateView::parse_lenient(&update.state).ok()?;
        match view.component(0x52)?.field(0)? {
            trove_entity::Val::Str(set) => Some(set),
            _ => None,
        }
    };
    let world = &mut player.world;
    let mut watched = Watched::default();
    let net = "clever_snare_effect_impact_large";

    // The watcher tells where it stands; the gemmed puppet 6 blocks off it. A Clever Snare held
    // full, once the switch's 4 s have run, from 8 blocks off, facing north: the large net.
    let [x, y, z] = status(&harness, puppet).await.position;
    world.send(&movement_update(watcher, [x, y, z], 1.0)).await;
    stand(gem, [x - 6.0, y, z]).await;
    let from_spot = [x + 8.0, y, z];
    stand(puppet, from_spot).await;
    let wait = Duration::from_millis(4_500).saturating_sub(switched.elapsed());
    watched.read_for(world, wait).await;
    let from = watched.log.len();
    assert!(press(puppet, "clever_snare", None).await);
    let thrown = Instant::now();
    let found = |log: &[RawMessage]| born(log, net).pop();
    let (_, first) = watched.until(world, from, found).await;
    let landed = first.position.expect("where the net lies");
    eprintln!("the large net lies at {landed:?}");

    // Three faes about where it lay and, after the darts, a spider between them.
    let spawn = async |mob: &str, count, dz: f32| {
        stand(puppet, [landed[0] - 3.0, landed[1], landed[2] + dz]).await;
        let mob = MobName::new(mob).unwrap();
        act(&harness, puppet, PuppetAction::Spawn { mob, count }).await;
        stand(puppet, from_spot).await;
    };
    spawn("fae", 3, 0.0).await;
    watched.read_for(world, Duration::from_millis(300)).await;
    let mut pack = status(&harness, puppet).await.mobs;
    pack.retain(|mob| (mob.asset_path.as_deref()).is_some_and(|path| path.starts_with("npc/fae")));
    pack.sort_by(|a, b| a.position[2].total_cmp(&b.position[2]));
    assert_eq!(pack.len(), 3);
    // The middle one stands where the net lay.
    let (near, ids) = (
        pack[1].clone(),
        pack.iter().map(|fae| fae.entity).collect::<Vec<_>>(),
    );
    let dart_hit = |log: &[RawMessage]| {
        let mine = |p: Vec<Param>| p.get(1) == Some(&Param::Int64(me as i64));
        log.iter()
            .position(|m| received_by(m, near.entity).is_some_and(mine))
    };
    // Darts from its east, past the other two.
    let mid = [near.position[0], near.position[1] + 1.0, near.position[2]];
    let side = [mid[0] + 6.0, near.position[1], mid[2]];
    let dart = async || {
        stand(puppet, side).await;
        assert!(press(puppet, "basic_attack", Some(mid)).await);
        stand(puppet, from_spot).await;
    };
    let from = watched.log.len();
    dart().await;
    watched.until(world, from, dart_hit).await;
    // The spider once the first net has gone, which would take it.
    let gone = |m: &RawMessage| reading::parse_object_despawn(m) == Some(first.entity);
    watched
        .until(world, 0, |log| log.iter().any(gone).then_some(()))
        .await;
    spawn("spider", 1, 1.0).await;

    // The second net, once the first throw's 4 s have run, on the pack: the faes rooted and under
    // its damage over time, and the spider's death a meat of the puppet's own, picked, one of the
    // gemmed Dino Tamer's within 20 blocks (the design's D7) and none the watcher's; a dart then
    // restarts the middle fae's damage over time.
    let wait = Duration::from_millis(4_200).saturating_sub(thrown.elapsed());
    watched.read_for(world, wait).await;
    let from = watched.log.len();
    assert!(press(puppet, "clever_snare", None).await);
    let netted = |log: &[RawMessage]| {
        let held = |name| ids.iter().all(|&fae| held(log, fae, name).is_some());
        (held("clever_snare_effect_snare") && held("clever_snare_effect_dot")).then_some(())
    };
    watched.until(world, from, netted).await;
    let meat = |log: &[RawMessage], owner: u64| {
        let cubes = log.iter().filter_map(cube_of);
        let mine = cubes.filter(|(_, item, own)| *own == owner && *item == path("meatenergy"));
        mine.map(|(cube, ..)| cube).collect::<Vec<_>>()
    };
    let cube = watched.until(world, from, |log| meat(log, me).pop()).await;
    let picked = |log: &[RawMessage]| {
        log.iter().position(|m| {
            let update = wire::WorldEntityUpdate::from_raw(m).ok();
            update.is_some_and(|update| update.entity_or_container_id as u64 == cube)
        })
    };
    watched.until(world, from, picked).await;
    let gemmed = status(&harness, gem).await.entity;
    let owners = [me, gemmed, watcher].map(|owner| meat(&watched.log[from..], owner).len());
    assert_eq!(owners, [1, 1, 0]);
    let dot = held(&watched.log[from..], near.entity, "clever_snare_effect_dot");
    let (dot, after) = (dot.expect("the damage over time").1, watched.log.len());
    dart().await;
    let reset = |m: &RawMessage| {
        (m.type_id == wire::WorldNetEvent::TYPE_ID).then_some(())?;
        let (at, name, params) = server_event(m);
        let rpc = params.get(1).and_then(Param::as_text);
        let of_dot = params.first() == Some(&Param::Int64(dot as i64));
        (at == near.entity && name == "ReceiveEffectRPC" && of_dot).then_some(())?;
        (rpc == Some(b"ResetActivationTime")).then_some(())
    };
    let renewed = |log: &[RawMessage]| log[dart_hit(log)?..].iter().find_map(reset);
    watched.until(world, after, renewed).await;

    // Dino Buddy, which the switch's 40 s held until the meat: taken, a dino comes, and bites.
    let from = watched.log.len();
    assert!(press(puppet, "meat_summon", Some(landed)).await);
    let dino = |log: &[RawMessage]| {
        let shown = log.iter().filter_map(reading::parse_object_spawn);
        let path = |s: &reading::ShownObject| s.asset_path.clone().unwrap_or_default();
        let mut dinos = shown.filter(|s| path(s).starts_with("npc/summon/dinosaur_summon_"));
        dinos.next().map(|dino| dino.entity)
    };
    let dino = watched.until(world, from, dino).await;
    let bitten = |log: &[RawMessage]| {
        let by_dino = |p: Vec<Param>| p.get(1) == Some(&Param::Int64(dino as i64));
        ids.iter()
            .find(|&&fae| log.iter().any(|m| received_by(m, fae).is_some_and(by_dino)))
    };
    watched.until(world, from, bitten).await;

    // Dino Mount once the switch's 40 s have run: the form's set and the 0x5C told, the form's
    // snare the large net at once; the off press 2.5 s after the on brings back the set and the
    // bar.
    let wait = Duration::from_millis(40_500).saturating_sub(switched.elapsed());
    watched.read_for(world, wait).await;
    let from = watched.log.len();
    assert!(press(puppet, "dinomount", None).await);
    let mounted = Instant::now();
    let formed = watched
        .until(world, from, |log| log.iter().find_map(set))
        .await;
    assert!(formed.contains("dinotamer_ultimate"), "{formed}");
    let form = watched
        .until(world, from, |log| {
            held(log, me, "dinomount_effect_spawn_default")
        })
        .await;
    let (snared, at) = (Instant::now(), watched.log.len());
    assert!(press(puppet, "ultimate/clever_snare", None).await);
    watched
        .until(world, at, |log| born(log, &format!("ultimate/{net}")).pop())
        .await;
    assert!(
        snared.elapsed() < Duration::from_millis(1_500),
        "{:?}",
        snared.elapsed()
    );
    let off = mounted + Duration::from_millis(2_500);
    let wait = off.saturating_duration_since(Instant::now());
    watched.read_for(world, wait).await;
    let at = watched.log.len();
    assert!(press(puppet, "dinomount", None).await);
    let back = watched
        .until(world, at, |log| log.iter().find_map(set))
        .await;
    assert!(!back.contains("ultimate"), "{back}");
    watched
        .until(world, at, |log| {
            removed_from(log, me, form.0, form.1).then_some(())
        })
        .await;
    assert!(!press(puppet, "ultimate/basic_attack", None).await);
    assert!(press(puppet, "basic_attack", None).await);

    // Dino Time: the gemmed bar holds the gem's mount alone, whose 0x5C the watcher is told.
    assert!(!press(gem, "dinomount", None).await);
    let from = watched.log.len();
    assert!(press(gem, "dinomount_dinotime", None).await);
    watched
        .until(world, from, |log| {
            held(log, gemmed, "dinomount_effect_spawn_dinotime")
        })
        .await;
}
