//! What a real client is shown of a visible puppet's actions, through `trovectl puppet act`'s
//! admin method: its chat lines on the AS connection (over its head on the say channel), its
//! emotes, swings, jumps, walks and class switches as another player's on the world connection,
//! and nothing of a hidden puppet.

mod support;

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
    let combat = trove_world::data::Data::builtin().tuning().combat;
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
