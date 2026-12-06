//! Moderation and server operations end to end (crate::moderation): bans, the maintenance lock,
//! the word list and the message of the day at login; mutes, spam reports, announcements and
//! kicks in chat; the shutdown countdown, its stop, and backups; the moderator's role, notes,
//! alts and the address deny list.

mod support;

use std::time::Duration;

use libretrv_admin::results::{
    AccountRecord, AccountSanctions, AddressBanInfo, Announced, BackupReport, Denied, Kicked,
    Lifted, ReportInfo, RoleInfo, Sanctioned, ServerState,
};
use libretrv_admin::{
    AccountParams, AccountPrivilegeParams, AccountRef, AdminError, BanParams, ChatText, DenyParams,
    InventoryGrantParams, KickParams, KickTo, LockParams, MotdParams, MuteParams, PrefabPath,
    PrivilegeName, ReportResolveParams, ReportsListParams, Request, Role, ServerSayParams,
    ShutdownParams, UndenyParams,
};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, Secret};

use support::*;

const ALPHA: u64 = 900_000_000_000_801;
const BETA: u64 = 900_000_000_000_802;

fn account(id: u64) -> AccountRef {
    AccountRef::Id(libretrv_admin::AccountId(id))
}

/// A login up to its `AUTH_RESP2`: the connection and the message.
async fn up_to_resp2(harness: &Harness, glyph: u64) -> (Client, wire::AuthResp2) {
    let ticket = ticket(glyph, "m@example.invalid");
    let mut conn = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut conn, VERSION).await);
    conn.send_login(&auth_login(glyph, &ticket)).await;
    conn.expect(wire::AuthResp1::TYPE_ID).await;
    let resp2 = conn.expect(wire::AuthResp2::TYPE_ID).await;
    (conn, wire::AuthResp2::from_raw(&resp2).unwrap())
}

/// The next `CHAT_ERROR` code on the AS.
async fn chat_error(conn: &mut Client) -> i32 {
    let message = conn.expect(wire::NetNm::TYPE_ID).await;
    let Ok(wire::NetNmInner::ChatError(error)) = wire::NetNm::from_raw(&message).unwrap().inner()
    else {
        panic!("not a chat error");
    };
    error.code.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bans_the_lock_the_word_list_and_the_message_of_the_day_meet_a_login() {
    let mut harness = Harness::start().await;
    let alpha = harness.allow_and_skip(ALPHA, "Alpha").await;
    let staff = harness.allow_and_skip(BETA, "Staffer").await;
    let mut admin = harness.admin().await;

    // A timed ban: the login gets AUTH_RESP2's result 14, $LoginBanned, and no follow-up asked.
    let banned: Sanctioned = admin
        .call_as(&Request::AccountBan(BanParams {
            account: account(alpha),
            reason: "spam".to_owned(),
            minutes: Some(60),
        }))
        .await
        .unwrap();
    assert!(banned.sanction.in_force && !banned.online);
    let (mut conn, resp2) = up_to_resp2(&harness, ALPHA).await;
    let result = resp2.unknown_0.expect("a result");
    assert_eq!(result.code, libretrvd::protocol::LOGIN_BANNED);
    conn.stays_open(Duration::from_millis(100)).await;
    let lifted: Lifted = admin
        .call_as(&Request::AccountUnban(AccountParams {
            account: account(alpha),
        }))
        .await
        .unwrap();
    assert_eq!(lifted.lifted, 1);
    let history: AccountSanctions = admin
        .call_as(&Request::AccountSanctions(AccountParams {
            account: account(alpha),
        }))
        .await
        .unwrap();
    assert_eq!(history.sanctions.len(), 1);
    assert!(!history.sanctions[0].in_force && history.sanctions[0].lifted_at.is_some());

    // The lock, kept over a restart: Alpha is told $ServersLocked after its follow-up; staff
    // passes, and reads the word list and the message of the day.
    let _: libretrv_admin::results::PrivilegeReport = admin
        .call_as(&Request::AccountPrivilege(AccountPrivilegeParams {
            account: account(staff),
            level: PrivilegeName::Staff,
        }))
        .await
        .unwrap();
    let motd = "Welcome to the test server";
    let _: ServerState = admin
        .call_as(&Request::ServerMotd(MotdParams {
            text: Some(ChatText::new(motd).unwrap()),
        }))
        .await
        .unwrap();
    let locked: ServerState = admin
        .call_as(&Request::ServerLock(LockParams { on: true }))
        .await
        .unwrap();
    assert!(locked.locked);
    drop(admin);
    harness.restart().await;
    let mut admin = harness.admin().await;
    let state: ServerState = admin.call_as(&Request::ServerState).await.unwrap();
    assert!(state.locked);
    assert_eq!(state.motd.as_deref(), Some(motd));

    let (mut conn, resp2) = up_to_resp2(&harness, ALPHA).await;
    assert!(resp2.unknown_0.is_none());
    conn.send_raw_pair(&login_followup(ALPHA, resp2.followup_token.unwrap()))
        .await;
    let refused = conn.expect(wire::NetNm::TYPE_ID).await;
    let Ok(wire::NetNmInner::NmWorldInfo(info)) = wire::NetNm::from_raw(&refused).unwrap().inner()
    else {
        panic!("not a world assignment");
    };
    assert_eq!(info.unknown_0, Some(libretrvd::protocol::SERVERS_LOCKED));

    // as_login checks the word list's frame; the message of the day follows it.
    let mut session = as_login(&harness, BETA, "s@example.invalid")
        .await
        .unwrap_or_else(|_| panic!("staff passes the lock"));
    assert_eq!(expect_system_line(&mut session.conn).await, motd);
    let _: ServerState = admin
        .call_as(&Request::ServerLock(LockParams { on: false }))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mutes_reports_announcements_and_kicks_reach_players() {
    // Beta, the second account, is a chat admin: it hears of spam reports.
    let harness = Harness::start_with(Options {
        chat_accounts: vec![2],
        ..Options::default()
    })
    .await;
    let alpha = harness.allow_and_skip(ALPHA, "Alpha").await;
    let beta = harness.allow_and_skip(BETA, "Beta").await;
    let mut admin = harness.admin().await;
    let mut a = enter(&harness, ALPHA, "a@example.invalid", 1).await;
    let mut b = enter(&harness, BETA, "b@example.invalid", 2).await;

    // Beta reports Alpha: "Report submitted.", the admins told, the queue holds it.
    let report = session_data(wire::ReportSpam {
        name: Some(Secret::new("Alpha".to_owned())),
        line: Some(Secret::new("line".to_owned())),
        ..Default::default()
    });
    b.as_conn.send(&report).await;
    let first = b.as_conn.expect(wire::NetNm::TYPE_ID).await;
    let second = b.as_conn.expect(wire::NetNm::TYPE_ID).await;
    let lines: Vec<_> = [&first, &second]
        .into_iter()
        .filter_map(libretrvd::reading::parse_system_line)
        .collect();
    assert!(lines[0].starts_with("Spam report 1:"), "{lines:?}");
    let reports: Vec<ReportInfo> = admin
        .call_as(&Request::ReportsList(ReportsListParams { all: false }))
        .await
        .unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(
        (reports[0].reporter.id.0, reports[0].reported.id.0),
        (beta, alpha)
    );
    assert_eq!(reports[0].against_open, 1);
    let resolved: ReportInfo = admin
        .call_as(&Request::ReportsResolve(ReportResolveParams {
            id: reports[0].id,
            outcome: "muted".to_owned(),
        }))
        .await
        .unwrap();
    assert_eq!(resolved.outcome.as_deref(), Some("muted"));

    // A mute: Alpha is told, its say line and whisper are refused with $ChatError_MuteInChannel.
    let muted: Sanctioned = admin
        .call_as(&Request::AccountMute(MuteParams {
            account: account(alpha),
            reason: "spam".to_owned(),
            minutes: Some(10),
            channel: None,
        }))
        .await
        .unwrap();
    assert!(muted.online);
    assert!(
        expect_system_line(&mut a.as_conn)
            .await
            .starts_with("An admin muted you in chat until")
    );
    a.as_conn.send(&chat_line("hello")).await;
    assert_eq!(chat_error(&mut a.as_conn).await, 9);
    let whisper = session_data(wire::SdSendChat {
        chat: wire::ChatMessage {
            unknown_5: Some(Secret::new("Beta".to_owned())),
            text: Secret::new("hi".to_owned()),
            channel: "#WHISPER".to_owned(),
            unknown_10: Some(true),
            ..wire::ChatMessage::default()
        },
        unknown_fields: Vec::new(),
    });
    a.as_conn.send(&whisper).await;
    assert_eq!(chat_error(&mut a.as_conn).await, 9);
    let _: Lifted = admin
        .call_as(&Request::AccountUnmute(AccountParams {
            account: account(alpha),
        }))
        .await
        .unwrap();
    assert_eq!(
        expect_system_line(&mut a.as_conn).await,
        "An admin lifted your chat mute."
    );
    a.as_conn.send(&whisper).await;
    assert_eq!(expect_player_line(&mut b.as_conn).await.text, "hi");

    // An announcement reaches both.
    let announced: Announced = admin
        .call_as(&Request::ServerSay(ServerSayParams {
            text: ChatText::new("Back soon").unwrap(),
            world: None,
        }))
        .await
        .unwrap();
    assert_eq!(announced.players, 2);
    for conn in [&mut a.as_conn, &mut b.as_conn] {
        loop {
            let message = conn.expect(wire::NetNm::TYPE_ID).await;
            if libretrvd::reading::parse_system_line(&message).as_deref() == Some("Back soon") {
                break;
            }
        }
    }

    // A kick: the official line, then the session ends; the history keeps it.
    let kicked: Kicked = admin
        .call_as(&Request::SessionKick(KickParams {
            account: account(alpha),
            to: KickTo::Off,
            line: None,
        }))
        .await
        .unwrap();
    assert_eq!(kicked.to, KickTo::Off);
    assert_eq!(
        expect_system_line(&mut a.as_conn).await,
        "$SlashCommand_Kick_KickedFromWorld"
    );
    a.as_conn.closed().await;
    let history: AccountSanctions = admin
        .call_as(&Request::AccountSanctions(AccountParams {
            account: account(alpha),
        }))
        .await
        .unwrap();
    let kinds: Vec<_> = history.sanctions.iter().map(|s| s.kind).collect();
    use libretrv_admin::results::SanctionKindName::{Kick, Mute};
    assert_eq!(kinds, [Kick, Mute]);
    assert_eq!((history.reports_open, history.reports_all), (0, 1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_countdown_locks_and_stops_and_a_backup_is_kept() {
    let mut harness = Harness::start().await;
    harness.allow_and_skip(ALPHA, "Alpha").await;
    let mut admin = harness.admin().await;
    let mut a = enter(&harness, ALPHA, "a@example.invalid", 1).await;

    // A backup while trvd runs: a checked copy in backups/ beside the database.
    let backup: BackupReport = admin.call_as(&Request::ServerBackup).await.unwrap();
    assert_eq!(backup.kept, 1);
    let path = std::path::PathBuf::from(&backup.path);
    assert_eq!(path.parent().unwrap(), harness.dir.path().join("backups"));
    assert!(backup.bytes > 0 && path.exists());

    // 16 s, within the last minute: logins locked at once, our line now and the official
    // 15-second line a second on; called off, the lock goes.
    let counting: ServerState = admin
        .call_as(&Request::ServerShutdown(ShutdownParams {
            seconds: Some(16),
            restart: false,
            cancel: false,
        }))
        .await
        .unwrap();
    assert!(counting.shutdown.is_some() && counting.locked);
    assert_eq!(
        expect_system_line(&mut a.as_conn).await,
        "The servers are coming down for an update in 16 seconds."
    );
    assert_eq!(
        expect_system_line(&mut a.as_conn).await,
        "$ScheduledShutdown_InFifteenSeconds"
    );
    let off: ServerState = admin
        .call_as(&Request::ServerShutdown(ShutdownParams {
            cancel: true,
            ..ShutdownParams::default()
        }))
        .await
        .unwrap();
    assert!(off.shutdown.is_none() && !off.locked);

    // Now, as a restart: trvd stops by itself and says it was one.
    let _: ServerState = admin
        .call_as(&Request::ServerShutdown(ShutdownParams {
            seconds: Some(0),
            restart: true,
            cancel: false,
        }))
        .await
        .unwrap();
    drop(admin);
    let server = harness.take_server();
    let restart = server.restart_flag();
    let stopped = tokio::time::timeout(TIMEOUT, server.run_until(std::future::pending())).await;
    assert!(matches!(stopped, Ok(Ok(()))));
    assert!(restart.load(std::sync::atomic::Ordering::Relaxed));
}

/// A moderator, on the moderator socket or in chat, mutes, notes and kicks but may not grant
/// items, announce or deny addresses; the record keeps the note and the alt link, and an admin's
/// address ban logs a player off and refuses its address until lifted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moderator_mutes_and_kicks_but_does_not_grant() {
    // Beta, the second account, moderates in chat.
    let harness = Harness::start_with(Options {
        moderators: vec![2],
        ..Options::default()
    })
    .await;
    let alpha = harness.allow_and_skip(ALPHA, "Alpha").await;
    let beta = harness.allow_and_skip(BETA, "Beta").await;
    let mut moderator = harness.moderator().await;
    let role: RoleInfo = moderator.call_as(&Request::AdminRole).await.unwrap();
    assert_eq!(role.role, Role::Moderator);
    assert!(role.methods.iter().any(|m| m == "session.kick"));
    assert!(!role.methods.iter().any(|m| m == "inventory.grant"));
    let mut a = enter(&harness, ALPHA, "a@example.invalid", 1).await;
    let mut b = enter(&harness, BETA, "b@example.invalid", 2).await;

    // The moderator socket mutes, but grants nothing: FORBIDDEN, and the bag is untouched.
    let muted: Sanctioned = moderator
        .call_as(&Request::AccountMute(MuteParams {
            account: account(alpha),
            reason: "spam".to_owned(),
            minutes: Some(10),
            channel: None,
        }))
        .await
        .unwrap();
    assert!(muted.online);
    assert!(
        expect_system_line(&mut a.as_conn)
            .await
            .starts_with("An admin muted you in chat until")
    );
    let grant = Request::InventoryGrant(InventoryGrantParams {
        account: account(alpha),
        prefab: PrefabPath::new("item/crafting/flux").unwrap(),
        count: 10,
    });
    let error = moderator.call(&grant).await.unwrap_err();
    assert_eq!(error.rpc().unwrap().code, AdminError::FORBIDDEN);

    // In chat: Beta unmutes Alpha and writes a note; `!say` is an admin's.
    b.as_conn.send(&chat_line("!unmute Alpha")).await;
    assert!(
        expect_system_line(&mut b.as_conn)
            .await
            .contains("1 lifted")
    );
    assert_eq!(
        expect_system_line(&mut a.as_conn).await,
        "An admin lifted your chat mute."
    );
    b.as_conn.send(&chat_line("!say Back soon")).await;
    assert_eq!(
        expect_system_line(&mut b.as_conn).await,
        "server.say is for admins."
    );
    b.as_conn
        .send(&chat_line("!note Alpha asked twice for a refund"))
        .await;
    assert!(
        expect_system_line(&mut b.as_conn)
            .await
            .starts_with("Noted")
    );
    // `/lobby reports`, the GM line the client sends on the AS, is `!reports`.
    let lobby = wire::Exe0f4e5584 {
        unknown_0: Some(Secret::new("reports".to_owned())),
        unknown_1: Some(Secret::new(String::new())),
        ..Default::default()
    };
    b.as_conn.send(&lobby.to_raw()).await;
    assert_eq!(
        expect_system_line(&mut b.as_conn).await,
        "No open spam reports."
    );

    // The record: the lifted mute, Beta's note, and Beta as an alt (both logged in from here).
    let record: AccountRecord = moderator
        .call_as(&Request::AccountRecord(AccountParams {
            account: account(alpha),
        }))
        .await
        .unwrap();
    assert_eq!(record.sanctions.len(), 1);
    assert!(!record.sanctions[0].in_force);
    assert_eq!(record.notes[0].author, format!("account {beta}"));
    assert_eq!(record.notes[0].text, "asked twice for a refund");
    let alts: Vec<u64> = record.alts.iter().map(|alt| alt.account.id.0).collect();
    assert_eq!(alts, [beta]);

    // The moderator socket kicks.
    let kicked: Kicked = moderator
        .call_as(&Request::SessionKick(KickParams {
            account: account(alpha),
            to: KickTo::Off,
            line: None,
        }))
        .await
        .unwrap();
    assert_eq!(kicked.to, KickTo::Off);
    assert_eq!(
        expect_system_line(&mut a.as_conn).await,
        "$SlashCommand_Kick_KickedFromWorld"
    );
    a.as_conn.closed().await;

    // Addresses are an admin's: the moderator is refused; the admin's ban of Beta's addresses
    // logs it off and refuses the next connection until it is lifted.
    let deny = Request::AccessDeny(DenyParams {
        network: None,
        account: Some(account(beta)),
        reason: "ban evasion".to_owned(),
        minutes: Some(5),
    });
    let error = moderator.call(&deny).await.unwrap_err();
    assert_eq!(error.rpc().unwrap().code, AdminError::FORBIDDEN);
    let mut admin = harness.admin().await;
    let denied: Denied = admin.call_as(&deny).await.unwrap();
    assert_eq!(denied.bans.len(), 1);
    assert!(denied.bans[0].in_force && denied.ended >= 1);
    b.as_conn.closed().await;
    let mut refused = Client::connect(harness.as_addr()).await;
    refused.closed().await;
    let lifted: AddressBanInfo = admin
        .call_as(&Request::AccessUndeny(UndenyParams {
            id: denied.bans[0].id,
        }))
        .await
        .unwrap();
    assert!(!lifted.in_force);
    enter(&harness, BETA, "b@example.invalid", 3).await;
}
