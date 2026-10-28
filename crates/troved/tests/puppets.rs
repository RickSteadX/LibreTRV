//! What a real client is shown of a visible puppet's actions, through `trovectl puppet act`'s
//! admin method: its chat lines on the AS connection (over its head on the say channel), its
//! emotes, swings, jumps, walks and class switches as another player's on the world connection,
//! and nothing of a hidden puppet.

mod support;

use std::time::Duration;

use trove_admin::results::PuppetStatus;
use trove_admin::{
    AccountId, AccountRef, ChatChannel, ChatText, ClassName, DisplayName, Emote, EntityRef,
    PuppetActParams, PuppetAction, PuppetAddParams, Request,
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
        let health = until_event(&mut player.world, puppet.entity, "SetHealthLocal").await;
        if health == [Param::Int64(0)] {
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
