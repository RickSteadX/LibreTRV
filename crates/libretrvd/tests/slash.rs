//! The server's slash commands end to end (crate::slash, crate::chat). These run on the world
//! connection: the chat's autocomplete gets the server's names on request, and a whisper
//! reaches its addressee. It comes back to the sender as "To:" its addressee, and `/r` answers
//! it. `/s` speaks on the say channel. `apropos_server` answers with its matches and an
//! unknown command with a line. On the AS, `/dnd` refuses whispers, `/chatlist` lists a
//! channel and `/hide` takes a player out of both. A GM's `clear<tab>inventorynoconfirm` is an
//! admin's.

mod support;

use std::time::Duration;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage, Secret};

use support::*;

const EMAIL_A: &str = "player.a@example.invalid";
const EMAIL_B: &str = "player.b@example.invalid";

const ALPHA: u64 = 900_000_000_000_601;
const BETA: u64 = 900_000_000_000_602;

/// A typed command the client has none of its own for, as its wildcard command sends it.
fn typed(name: &str, rest: &str) -> RawMessage {
    wire::SlashCommand {
        command: Some(Secret::new(name.to_owned())),
        arguments: Some(Secret::new(rest.to_owned())),
        ..wire::SlashCommand::default()
    }
    .to_raw()
}

/// `/whisper <to> <text>` as the client sends it on the AS.
fn whisper(to: &str, text: &str) -> RawMessage {
    session_data(wire::SdSendChat {
        chat: wire::ChatMessage {
            unknown_5: Some(Secret::new(to.to_owned())),
            text: Secret::new(text.to_owned()),
            channel: "#WHISPER".to_owned(),
            unknown_10: Some(true),
            ..wire::ChatMessage::default()
        },
        unknown_fields: Vec::new(),
    })
}

/// The next `CHAT_MESSAGE` the AS sends: `(sender, addressee, text, channel)`.
async fn as_line(conn: &mut Client) -> (String, Option<String>, String, String) {
    let message = conn.expect(wire::NetNm::TYPE_ID).await;
    let Ok(wire::NetNmInner::ChatMessage(line)) = wire::NetNm::from_raw(&message).unwrap().inner()
    else {
        panic!("not a chat line");
    };
    let text = |text: &Secret<String>| text.expose().clone();
    (
        line.sender_name.as_ref().map(text).unwrap_or_default(),
        line.unknown_5.as_ref().map(text),
        text(&line.text),
        line.channel,
    )
}

/// The next system line on the world connection: its text.
async fn world_line(conn: &mut Client) -> String {
    let message = conn.expect(wire::ChatMessage::TYPE_ID).await;
    let line = wire::ChatMessage::from_raw(&message).unwrap();
    assert_eq!(line.channel, "#INFO");
    line.text.expose().clone()
}

/// The next `NET_NM`'s inner message on the AS.
async fn as_inner(conn: &mut Client) -> wire::NetNmInner {
    let message = conn.expect(wire::NetNm::TYPE_ID).await;
    wire::NetNm::from_raw(&message).unwrap().inner().unwrap()
}

/// `CHAT_ERROR {0: code, 1: argument}`.
fn refusal(code: i32, argument: Option<&str>) -> wire::NetNmInner {
    wire::NetNmInner::ChatError(wire::ChatError {
        code: Some(code),
        argument: argument.map(|name| Secret::new(name.to_owned())),
        ..Default::default()
    })
}

/// The names of the next `CHAT_CHANNEL_LIST`, which must name the hub's say channel.
async fn listed(conn: &mut Client) -> Vec<String> {
    let wire::NetNmInner::ChatChannelList(list) = as_inner(conn).await else {
        panic!("not a channel list");
    };
    assert_eq!(
        list.channel_name
            .map(|name| name.expose().clone())
            .as_deref(),
        Some(HUB_SAY)
    );
    let names = list.players.unwrap_or_default().into_iter();
    names.map(|name| name.expose().clone()).collect()
}

fn owned(
    sender: &str,
    to: Option<&str>,
    text: &str,
    channel: &str,
) -> (String, Option<String>, String, String) {
    let to = to.map(str::to_owned);
    (sender.to_owned(), to, text.to_owned(), channel.to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lists_commands_and_answers_say() {
    // Alpha, the first account, is a chat admin.
    let harness = Harness::start_with(Options {
        chat_accounts: vec![1],
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(ALPHA, "Alpha").await;
    harness.allow_and_skip(BETA, "Beta").await;
    let mut alpha = enter(&harness, ALPHA, EMAIL_A, 1).await;
    let mut beta = enter(&harness, BETA, EMAIL_B, 2).await;
    expect_arrival(&mut alpha.world).await;
    expect_arrival(&mut beta.world).await;

    // The autocomplete's one request: the names trvd serves, the wiki's.
    let request = wire::SlashCommandListRequest {
        unknown_0: Some(0),
        ..Default::default()
    };
    alpha.world.send(&request.to_raw()).await;
    let list = alpha.world.expect(wire::SlashCommandList::TYPE_ID).await;
    let list = wire::SlashCommandList::from_raw(&list).unwrap();
    let names: Vec<String> = (list.commands.unwrap_or_default().into_iter())
        .map(|name| name.expose().clone())
        .collect();
    assert_eq!(
        names,
        [
            "say",
            "reply",
            "joinworld",
            "clubworld",
            "respawn",
            "kick",
            "region",
            "redeem",
            "chaosfactor"
        ]
    );

    // A whisper, its name in any case: Alpha hears it from Beta, Beta gets its copy to Alpha.
    beta.as_conn.send(&whisper("alpha", "psst")).await;
    let heard = as_line(&mut alpha.as_conn).await;
    assert_eq!(heard, owned("Beta", None, "psst", "#WHISPER"));
    let copy = as_line(&mut beta.as_conn).await;
    assert_eq!(copy, owned("Beta", Some("Alpha"), "psst", "#WHISPER"));

    // `/r`: to the last whisperer, Beta.
    alpha.world.send(&typed("r", "back")).await;
    let heard = as_line(&mut beta.as_conn).await;
    assert_eq!(heard, owned("Alpha", None, "back", "#WHISPER"));
    let copy = as_line(&mut alpha.as_conn).await;
    assert_eq!(copy, owned("Alpha", Some("Beta"), "back", "#WHISPER"));

    // `/s`: the say channel of the hub, heard by Beta and echoed to Alpha.
    alpha.world.send(&typed("s", "near")).await;
    for listener in [&mut beta, &mut alpha] {
        let line = expect_player_line(&mut listener.as_conn).await;
        assert_eq!(line, said("Alpha", "near", HUB_SAY));
    }

    // `/apropos join` sends its server part; an unknown name gets a line.
    alpha.world.send(&typed("apropos_server", "JOIN")).await;
    assert_eq!(world_line(&mut alpha.world).await, "- joinworld");
    alpha.world.send(&typed("frobnicate", "")).await;
    assert_eq!(world_line(&mut alpha.world).await, "Unknown command.");

    // A GM's `clear<tab>inventorynoconfirm`: an admin's tab is emptied, anyone else refused.
    alpha
        .world
        .send(&typed("clearcurrencyinventorynoconfirm", ""))
        .await;
    let cleared = loop {
        let message = alpha.world.next().await;
        if message.type_id == wire::ChatMessage::TYPE_ID {
            break wire::ChatMessage::from_raw(&message)
                .unwrap()
                .text
                .expose()
                .clone();
        }
    };
    assert!(cleared.starts_with("Cleared "), "{cleared}");
    beta.world
        .send(&typed("clearallinventorynoconfirm", ""))
        .await;
    assert_eq!(
        world_line(&mut beta.world).await,
        "Only an admin may do that."
    );

    // A whisper to nobody online: `$ChatError_PlayerOffline`.
    beta.as_conn.send(&whisper("Gamma", "anyone?")).await;
    assert_eq!(as_inner(&mut beta.as_conn).await, refusal(1, None));

    // `/dnd`: confirmed, and Beta's whisper refused with `$ChatError_TargetDND` naming Alpha.
    let dnd = |on| {
        session_data(wire::DoNotDisturb {
            on: Some(on),
            ..Default::default()
        })
    };
    alpha.as_conn.send(&dnd(true)).await;
    let confirmed = as_inner(&mut alpha.as_conn).await;
    assert!(matches!(confirmed, wire::NetNmInner::DoNotDisturb(ref set) if set.on == Some(true)));
    beta.as_conn.send(&whisper("Alpha", "hello?")).await;
    assert_eq!(as_inner(&mut beta.as_conn).await, refusal(2, Some("Alpha")));
    alpha.as_conn.send(&dnd(false)).await;
    as_inner(&mut alpha.as_conn).await;

    // `/chatlist` of the hub's say channel: both, by name.
    let chatlist = session_data(wire::ChatChannelListRequest {
        channel_name: Some(Secret::new(HUB_SAY.to_owned())),
        ..Default::default()
    });
    beta.as_conn.send(&chatlist).await;
    assert_eq!(listed(&mut beta.as_conn).await, ["Alpha", "Beta"]);

    // `/hide`: Alpha is marked offline, gone from the list and offline to whispers.
    let hide = session_data(wire::SdSetPresence {
        unknown_0: None,
        ..Default::default()
    });
    alpha.as_conn.send(&hide).await;
    assert_eq!(
        expect_system_line(&mut alpha.as_conn).await,
        "$LS_MarkedOffline"
    );
    beta.as_conn.send(&chatlist).await;
    assert_eq!(listed(&mut beta.as_conn).await, ["Beta"]);
    beta.as_conn.send(&whisper("Alpha", "there?")).await;
    assert_eq!(as_inner(&mut beta.as_conn).await, refusal(1, None));

    for player in [&mut alpha, &mut beta] {
        player.as_conn.stays_open(Duration::from_millis(200)).await;
        player.world.stays_open(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whispers_reach_a_name_just_chosen() {
    // Beta has no name yet and types it at its first login.
    let items = &libretrvd::world::tables::placeholder().items;
    let entry = libretrvd::HubEntry::synthetic(None).unwrap();
    let start = libretrv_world::new_start::NewStart::builtin().clone();
    let harness = Harness::start_with(Options {
        content: Some(std::sync::Arc::new(entry.with_new_start(start, items))),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(ALPHA, "Alpha").await;
    harness.allow_unnamed(BETA).await;
    let mut alpha = enter(&harness, ALPHA, EMAIL_A, 1).await;
    let mut beta = enter_naming(&harness, BETA, EMAIL_B, 2, Some("Beta")).await;

    alpha.as_conn.send(&whisper("Beta", "welcome")).await;
    let copy = as_line(&mut alpha.as_conn).await;
    assert_eq!(copy, owned("Alpha", Some("Beta"), "welcome", "#WHISPER"));
    let heard = as_line(&mut beta.as_conn).await;
    assert_eq!(heard, owned("Alpha", None, "welcome", "#WHISPER"));

    beta.as_conn.send(&whisper("Alpha", "thanks")).await;
    let copy = as_line(&mut beta.as_conn).await;
    assert_eq!(copy, owned("Beta", Some("Alpha"), "thanks", "#WHISPER"));
    let heard = as_line(&mut alpha.as_conn).await;
    assert_eq!(heard, owned("Beta", None, "thanks", "#WHISPER"));

    let chatlist = session_data(wire::ChatChannelListRequest {
        channel_name: Some(Secret::new(HUB_SAY.to_owned())),
        ..Default::default()
    });
    alpha.as_conn.send(&chatlist).await;
    assert_eq!(listed(&mut alpha.as_conn).await, ["Alpha", "Beta"]);
}
