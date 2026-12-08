//! Clubs end to end. A player's clubs come on its AS connection
//! once its local player exists, keyed by the social id its own entity carries; an invite reaches
//! the invited player as the club's state, and its accept makes it a member for both. A Club Card's
//! name makes a club, and the club window's events rank, kick and disband; the card's and the
//! permission grid's answers are world notices, the others `#INFO` lines. A club's chat channel
//! carries a member's line to every member whose rank holds Listen. The club window's ENTER CLUB
//! takes a member into its club's own world, and a visitor into any club's world but a vault
//! club's or one whose club blocked it.

mod support;

use std::sync::Arc;

use libretrv_admin::Request;
use libretrv_admin::results::ClubSummary;
use libretrv_client::{Event, Session};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Blob, Message, RawMessage};
use libretrv_content::tables::{ClubType, ItemCatalog, ItemDef};
use libretrv_entity::{EntityView, ObjectView, UpdateView, Val};
use libretrv_store::{AccountId, Actor, ItemRow, NewClub, Store};
use libretrv_world::inventory::ContainerKind;
use libretrvd::protocol::WorldDefinition;
use libretrvd::protocol::clubs::{CLUB_CLASS, CLUB_COMPONENT, club_channel_name};
use libretrvd::reading::parse_player_line;
use libretrvd::world::net_event::{self, Param};

use support::e2e::login;
use support::*;

const GLYPH_A: u64 = 900_000_000_000_601;
const GLYPH_B: u64 = 900_000_000_000_602;
const EMAIL_A: &str = "zqclub.a@example.invalid";
const EMAIL_B: &str = "zqclub.b@example.invalid";

/// Two accounts, A (1) and B (2).
fn accounts(store: &mut Store) {
    let admin = Actor::Admin { uid: 1, pid: 1 };
    for (glyph, name) in [(GLYPH_A, "Zqa"), (GLYPH_B, "Zqb")] {
        let account = store
            .accounts()
            .allow(admin, &glyph.to_string(), Some(name))
            .unwrap();
        store.import().skip(admin, account.id).unwrap();
    }
}

/// [`accounts`], and A's club, made in the store before trvd loads its book.
fn seed(store: &mut Store) {
    accounts(store);
    let club = NewClub {
        name: "Zq Crew".to_owned(),
        kind: 0,
        creator: AccountId(1),
        primary: true,
        position: 0,
        joined_at: 1_000,
        template: 2,
    };
    store.clubs().create(Actor::server(), &club).unwrap();
}

/// The next `CLUB_STATE` on an AS connection, other `NET_NM` skipped: its club id and the members
/// of its club object by key with their rank (none for a removal).
async fn club_state(conn: &mut Client) -> (i64, Vec<(u64, Val)>) {
    loop {
        let message = conn.expect(wire::NetNm::TYPE_ID).await;
        let nm = wire::NetNm::from_raw(&message).unwrap();
        let Ok(wire::NetNmInner::ClubState(state)) = nm.inner() else {
            continue;
        };
        let Some(blob) = &state.club else {
            return (state.club_id.unwrap(), Vec::new());
        };
        let club = ObjectView::parse(CLUB_CLASS, blob.expose()).unwrap();
        let Some(Val::List(ranks)) = club.get(0, 11) else {
            panic!("f11");
        };
        assert_eq!(ranks.len(), 9, "f11 holds ranks 0 to 8");
        let Some(Val::Map(members)) = club.get(0, 4) else {
            panic!("f4");
        };
        let ranks = members.into_iter().map(|(key, member)| match member {
            Val::Obj(member) => (key, member.get(0, 1).cloned().unwrap()),
            other => panic!("a member {other:?}"),
        });
        return (state.club_id.unwrap(), ranks.collect());
    }
}

/// The next system line on an AS connection, `CLUB_STATE`s skipped.
async fn line(conn: &mut Client) -> String {
    loop {
        let message = conn.expect(wire::NetNm::TYPE_ID).await;
        if let Some(text) = libretrvd::reading::parse_system_line(&message) {
            return text;
        }
    }
}

/// The next world notice on a world connection, other messages skipped: its key and arguments,
/// and whether an update of `entity`'s ability bar 0x194 came before it (a used card's wait).
async fn notice(conn: &mut Client, entity: u64) -> (String, Vec<String>, bool) {
    let mut bar = false;
    loop {
        let message = conn.next().await;
        if message.type_id == wire::WorldLocNotification::TYPE_ID {
            let notice = wire::WorldLocNotification::from_raw(&message).unwrap();
            assert_eq!(notice.unknown_3, Some(-65_536));
            return (notice.key, notice.unknown_4.unwrap_or_default(), bar);
        }
        if message.type_id == wire::WorldEntityUpdate::TYPE_ID
            && message.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(entity))
        {
            let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
            bar |= UpdateView::parse(&run).unwrap().component(0x194).is_some();
        }
    }
}

/// The primary club 0x188 f1 shows in the next update of `entity` that changes it.
async fn primary_shown(conn: &mut Client, entity: u64) -> Option<Val> {
    loop {
        let message = conn.next().await;
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID
            || message.field(0).and_then(|f| f.value.as_int()) != Some(i128::from(entity))
        {
            continue;
        }
        let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        if let Some(clubs) = UpdateView::parse(&run).unwrap().component(CLUB_COMPONENT) {
            return clubs.get(0, 1);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invite_joins_a_club() {
    let harness = Harness::start_with(Options {
        prepare: Some(Box::new(seed)),
        ..Options::default()
    })
    .await;
    let mut a = enter(&harness, GLYPH_A, EMAIL_A, 61).await;

    // After A's world entry: its club, keyed by the social id of its own entity (0x00 s1 f3),
    // and its own 0x188 showing it primary.
    let (club, members) = club_state(&mut a.as_conn).await;
    let own = a.loaded.field(2).unwrap().value.as_bytes().unwrap();
    let own = EntityView::parse(own).unwrap();
    let Some(Val::I64(social)) = own.component(0).unwrap().get(1, 3) else {
        panic!("the own social id");
    };
    assert_eq!(members, [(social as u64, Val::Int(8))]);
    assert_eq!(
        own.component(CLUB_COMPONENT).unwrap().get(0, 1),
        Some(Val::I64(club))
    );

    // A invites B by name: both hold the invite, B at rank 1 (the client's prompt).
    let mut b = enter(&harness, GLYPH_B, EMAIL_B, 62).await;
    // B's entry is done once A is shown to it: its clubs went out before (`clubs::entered_world`),
    // so they cannot follow the invite as a second state.
    expect_arrival(&mut b.world).await;
    let invite = wire::ClubCommand {
        word: Some(4),
        rest: Some(libretrv_codec::Secret::new("zqb Zq Crew".to_owned())),
        ..wire::ClubCommand::default()
    };
    a.as_conn.send(&session_data(invite)).await;
    let (_, invited) = club_state(&mut b.as_conn).await;
    assert_eq!(invited[1], (2, Val::Int(1)));
    // The answer goes before the state (OBSERVED, the accept's).
    assert_eq!(line(&mut a.as_conn).await, "$ClubCommand_InviteSent");
    assert_eq!(club_state(&mut a.as_conn).await.1.len(), 2);

    // B's prompt accepts: a Member for both, the club B's primary one.
    let accept = wire::ClubInviteAccept {
        unknown_0: Some(2),
        unknown_1: Some(club),
        ..wire::ClubInviteAccept::default()
    };
    b.as_conn.send(&session_data(accept)).await;
    assert_eq!(
        line(&mut b.as_conn).await,
        "$ClubCommand_AcceptInvite_Success"
    );
    let (_, joined) = club_state(&mut b.as_conn).await;
    assert_eq!(joined, [(1, Val::Int(8)), (2, Val::Int(3))]);
    assert_eq!(club_state(&mut a.as_conn).await.1, joined);
    assert_eq!(
        primary_shown(&mut b.world, b.entity).await,
        Some(Val::I64(club))
    );
}

/// The inner types of an AS login's frames, each frame's in order.
fn inner_types(notices: &[Vec<RawMessage>]) -> Vec<Vec<u32>> {
    let inner = |message: &RawMessage| wire::NetNm::from_raw(message).unwrap().inner_type;
    let frame = |frame: &Vec<RawMessage>| frame.iter().map(inner).collect();
    notices.iter().map(frame).collect()
}

/// A's club goes in A's login frames, a frame of its own before `NM_ACCOUNT_ID`'s (OBSERVED, aw),
/// so the club window is filled before the first world loads; B, only invited, gets none there:
/// its invite comes after its world entry, where the client prompts (FACT `FUN_1402357c0`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn club_state_goes_in_the_login_frames() {
    let prepare = |store: &mut Store| {
        seed(store);
        let invite = libretrv_store::MemberRow {
            club: libretrv_store::ClubId(1),
            account: AccountId(2),
            name: None,
            rank: 1,
            joined_at: 1_000,
            join_chat: true,
            position: 0,
            primary: false,
            power_rank: 0,
            last_online: None,
        };
        let change = [libretrv_store::ClubChange::Member(invite)];
        store.clubs().write(Actor::server(), None, &change).unwrap();
    };
    let harness = Harness::start_with(Options {
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let state = wire::ClubState::TYPE_ID;
    let account_id = wire::NmAccountId::TYPE_ID;
    let a = as_login(&harness, GLYPH_A, EMAIL_A).await.ok().unwrap();
    let frames = inner_types(&a.notices);
    let club_frame = frames.iter().position(|frame| frame == &[state]);
    let id_frame = frames.iter().position(|frame| frame.contains(&account_id));
    assert_eq!(club_frame.map(|at| at + 1), id_frame, "{frames:?}");
    let blob = a.notices[club_frame.unwrap()][0].clone();
    let nm = wire::NetNm::from_raw(&blob).unwrap();
    let Ok(wire::NetNmInner::ClubState(club)) = nm.inner() else {
        panic!("not a club state");
    };
    assert_eq!(club.club_id, Some(1));

    let b = as_login(&harness, GLYPH_B, EMAIL_B).await.ok().unwrap();
    let frames = inner_types(&b.notices);
    assert!(
        !frames.iter().flatten().any(|&inner| inner == state),
        "{frames:?}"
    );
}

/// A disbanded club stays in the store detached: `club.detached` lists it with its chests' filled
/// slots, `club.restore` brings it back under a Master, who is sent it (the club window shows it
/// again), and `club.purge` deletes an empty one with its world but refuses one whose chest holds
/// an item.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_detached_club_comes_back_and_an_empty_one_purges() {
    use libretrv_admin::results::{DetachedClub, PurgedClub};
    use libretrv_admin::{AccountRef, ClubIdParams, ClubParams, ClubRestoreParams};

    let prepare = |store: &mut Store| {
        seed(store);
        let two = NewClub {
            name: "Zq Two".to_owned(),
            kind: 0,
            creator: AccountId(1),
            primary: false,
            position: 1,
            joined_at: 1_000,
            template: 1,
        };
        store.clubs().create(Actor::server(), &two).unwrap();
        let deposit = libretrv_store::ChestRow {
            slot: 0,
            prefab: "item/zq_ore".into(),
            count: 3,
            data: None,
        };
        let crew = libretrv_store::ClubId(1);
        store
            .club_chest_items()
            .write(crew, false, &[deposit], &[])
            .unwrap();
    };
    let harness = Harness::start_with(Options {
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;
    for club in ["Zq Crew", "Zq Two"] {
        let disband = Request::ClubDisband(ClubParams { club: club.into() });
        admin.call(&disband).await.unwrap();
    }
    let detached: Vec<DetachedClub> = admin.call_as(&Request::ClubDetached).await.unwrap();
    let slots: Vec<(u64, u64)> = detached.iter().map(|c| (c.id, c.chest_slots)).collect();
    assert_eq!(slots, [(1, 1), (2, 0)]);

    // The club whose chest holds an item stays; the empty one goes, its world with it.
    let purge = |club| Request::ClubPurge(ClubIdParams { club });
    assert!(
        admin.call(&purge(1)).await.is_err(),
        "an item is never destroyed"
    );
    let purged: PurgedClub = admin.call_as(&purge(2)).await.unwrap();
    let mut store = Store::open(&harness.db_path).unwrap();
    assert!(
        store
            .worlds()
            .get(libretrv_store::WorldId(purged.world.0.cast_signed()))
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .clubs()
            .get(libretrv_store::ClubId(2))
            .unwrap()
            .is_none()
    );

    // A, logged in, gets its club back with its chest.
    let mut a = enter(&harness, GLYPH_A, EMAIL_A, 66).await;
    let restore = Request::ClubRestore(ClubRestoreParams {
        club: 1,
        master: AccountRef::Id(libretrv_admin::AccountId(1)),
    });
    let restored: ClubSummary = admin.call_as(&restore).await.unwrap();
    assert_eq!((restored.id, restored.name.as_str()), (1, "Zq Crew"));
    assert_eq!(
        club_state(&mut a.as_conn).await,
        (1, vec![(1, Val::Int(8))])
    );
    let detached: Vec<DetachedClub> = admin.call_as(&Request::ClubDetached).await.unwrap();
    assert!(detached.is_empty());
    assert_eq!(
        store
            .club_chest_items()
            .load(libretrv_store::ClubId(1), false)
            .unwrap()
            .len(),
        1
    );
}

/// The next `CLUB_STATE` on an AS connection, other `NET_NM` skipped: its custom rank names, f10,
/// by rank.
async fn rank_names(conn: &mut Client) -> Vec<(u64, String)> {
    loop {
        let message = conn.expect(wire::NetNm::TYPE_ID).await;
        let nm = wire::NetNm::from_raw(&message).unwrap();
        let Ok(wire::NetNmInner::ClubState(state)) = nm.inner() else {
            continue;
        };
        let blob = state.club.unwrap();
        let club = ObjectView::parse(CLUB_CLASS, blob.expose()).unwrap();
        let Some(Val::Map(names)) = club.get(0, 10) else {
            panic!("f10");
        };
        let name = |(rank, entry): (u64, Val)| match entry {
            Val::Obj(entry) => match entry.get(0, 0) {
                Some(Val::Str(name)) => (rank, name.clone()),
                other => panic!("a rank name {other:?}"),
            },
            other => panic!("a rank name entry {other:?}"),
        };
        return names.into_iter().map(name).collect();
    }
}

/// `/club setrankname "Zq Crew" Member "Crew"` comes as `CLUB_COMMAND` 14 with the rank's number
/// (FACT `FUN_140484a20`): the club's state names rank 3 so, and the Master is told it took.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn setrankname_renames_the_rank_in_the_club_state() {
    let harness = Harness::start_with(Options {
        prepare: Some(Box::new(seed)),
        ..Options::default()
    })
    .await;
    let mut a = enter(&harness, GLYPH_A, EMAIL_A, 65).await;
    assert!(rank_names(&mut a.as_conn).await.is_empty());
    let rename = wire::ClubCommand {
        word: Some(14),
        rest: Some(libretrv_codec::Secret::new(
            r#""Zq Crew" 3 "Crew""#.to_owned(),
        )),
        ..wire::ClubCommand::default()
    };
    a.as_conn.send(&session_data(rename)).await;
    assert_eq!(line(&mut a.as_conn).await, "$ClubCommand_SetRankSuccess");
    assert_eq!(rank_names(&mut a.as_conn).await, [(3, "Crew".to_owned())]);
}

const CARD: &str = "item/clubcard";

/// A net event as the real client sends it, field 4 the handling component.
fn client_event(actor: u64, name: &str, params: &[Param], component: Option<u32>) -> RawMessage {
    wire::WorldNetEvent {
        entity_id: actor,
        params: Blob::new("NetEventParams", net_event::encode_params(params)),
        event_name: name.to_owned(),
        event_constant: component,
        ..Default::default()
    }
    .to_raw()
}

/// A club window event of the own 0x188.
fn window(own: u64, name: &str, params: &[Param]) -> RawMessage {
    client_event(own, name, params, Some(net_event::CLUB_COMPONENT_ID))
}

/// The card's name prompt answered: `Consume (name, i64, i64)` on its 0x19E, in
/// `ReceiveItemRPCFromClient`'s wrapping in the bag (INFERRED).
fn card_named(own: u64, card: i64, name: &str) -> RawMessage {
    let consume = [Param::text(name), Param::Int64(0), Param::Int64(0)];
    let mut payload = net_event::encode_params(&consume);
    payload.push(0x00);
    let params = [
        Param::Int64(card),
        Param::text(net_event::CONSUME),
        Param::Int(net_event::CLUB_CARD_COMPONENT_ID.into()),
        Param::Int64(0),
        Param::text(payload),
    ];
    let bag = Some(ContainerKind::Adventure.index());
    client_event(own, net_event::RECEIVE_ITEM_RPC_FROM_CLIENT, &params, bag)
}

/// The id of the item in the bag's first slot of `player`'s own entity at its entry.
fn first_in_bag(player: &Player) -> i64 {
    let own = player.loaded.field(2).unwrap().value.as_bytes().unwrap();
    let own = EntityView::parse(own).unwrap();
    let Some(Val::List(slots)) = own.component(0x196).unwrap().get(0, 0) else {
        panic!("no bag");
    };
    let Val::Obj(slot) = &slots[0] else {
        panic!("not a slot");
    };
    let Some(Val::Prefab { id, .. }) = slot.get(0, 0) else {
        panic!("not a prefab pointer");
    };
    *id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_window_ranks_kicks_and_disbands() {
    let card = ItemDef {
        category: "Items".into(),
        club_card: Some(ClubType::World),
        ..ItemDef::new(CARD)
    };
    let placeholder = Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    let content = placeholder.with_items(ItemCatalog::from_items(vec![card]));
    let prepare = |store: &mut Store| {
        accounts(store);
        let (container, prefab) = (ContainerKind::Adventure.index(), CARD.to_owned());
        let row = ItemRow {
            container,
            slot: 0,
            prefab,
            count: 1,
            data: None,
        };
        store.items().write(AccountId(1), &[row], &[]).unwrap();
    };
    let harness = Harness::start_with(Options {
        world_content: Some(Arc::new(content)),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let mut a = enter(&harness, GLYPH_A, EMAIL_A, 63).await;
    let mut b = enter(&harness, GLYPH_B, EMAIL_B, 64).await;

    // A names its card: it waits on the bar, then the club, A the Master, and the world notice
    // naming it; the card is gone, so a second name is refused.
    let held = first_in_bag(&a);
    a.world.send(&card_named(a.entity, held, "Zq Crew")).await;
    let (club, members) = club_state(&mut a.as_conn).await;
    assert_eq!(members, [(1, Val::Int(8))]);
    let made = notice(&mut a.world, a.entity).await;
    let named = vec!["Zq Crew".to_owned()];
    assert_eq!(made, ("$Club_Create_Response_Success".into(), named, true));
    a.world.send(&card_named(a.entity, held, "Zq Two")).await;
    let refused = notice(&mut a.world, a.entity).await;
    assert_eq!(refused.0, "$ClubCommand_InsufficientPrivileges");

    // The window's Invite reaches B, whose accept makes it a Member; PromoteMember an Enforcer.
    let invite = [Param::Int64(club), Param::text("zqb")];
    a.world.send(&window(a.entity, "Invite", &invite)).await;
    assert_eq!(club_state(&mut b.as_conn).await.1[1], (2, Val::Int(1)));
    let accept = wire::ClubInviteAccept {
        unknown_0: Some(2),
        unknown_1: Some(club),
        ..wire::ClubInviteAccept::default()
    };
    b.as_conn.send(&session_data(accept)).await;
    assert_eq!(club_state(&mut b.as_conn).await.1[1], (2, Val::Int(3)));
    let promote = [Param::Int64(club), Param::Int64(2), Param::Int(5)];
    a.world
        .send(&window(a.entity, "PromoteMember", &promote))
        .await;
    assert_eq!(club_state(&mut b.as_conn).await.1[1], (2, Val::Int(5)));

    // KickMember: B is told the club is gone for it, A keeps it alone.
    let kick = [Param::Int64(club), Param::Int64(2)];
    a.world.send(&window(a.entity, "KickMember", &kick)).await;
    assert_eq!(club_state(&mut b.as_conn).await, (club, Vec::new()));
    // A's answer, after the invite's and the promote's, then the state of the club it kept.
    while line(&mut a.as_conn).await != "$ClubCommand_MemberKicked" {}
    loop {
        let (_, members) = club_state(&mut a.as_conn).await;
        if members.len() == 1 {
            break;
        }
    }

    // Disband: A is told, and no live club is left.
    a.world
        .send(&window(a.entity, "Disband", &[Param::Int64(club)]))
        .await;
    assert_eq!(club_state(&mut a.as_conn).await, (club, Vec::new()));
    let mut admin = harness.admin().await;
    let clubs: Vec<ClubSummary> = admin.call_as(&Request::ClubList).await.unwrap();
    assert!(clubs.is_empty());
}

/// The permission grid's box answers as the official server does (OBSERVED, the 2026-12-05
/// capture): a world notice naming the permission's install key, then the club's state, and no
/// `#INFO` line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rank_permission_change_answers_with_a_world_notice() {
    let harness = Harness::start_with(Options {
        prepare: Some(Box::new(seed)),
        ..Options::default()
    })
    .await;
    let mut a = enter(&harness, GLYPH_A, EMAIL_A, 67).await;
    let (club, _) = club_state(&mut a.as_conn).await;
    // A Captain's (4) Invite box ticked: `SetRankPermission (club, 4, 6, uint 2)`.
    let invite = libretrv_world::clubs::Permission::Invite.id();
    let grant = [
        Param::Int64(club),
        Param::Int(4),
        Param::Int(invite.into()),
        Param::Uint(2),
    ];
    a.world
        .send(&window(a.entity, "SetRankPermission", &grant))
        .await;
    let (key, args, _) = notice(&mut a.world, a.entity).await;
    assert_eq!(key, "$ClubZone_AddRankPermissions_Success");
    assert_eq!(args, ["$ClubRankPermissions_Invite"]);
    loop {
        let message = a.as_conn.expect(wire::NetNm::TYPE_ID).await;
        assert_eq!(libretrvd::reading::parse_system_line(&message), None);
        let nm = wire::NetNm::from_raw(&message).unwrap();
        if let Ok(wire::NetNmInner::ClubState(state)) = nm.inner() {
            assert_eq!(state.club_id, Some(club));
            break;
        }
    }
}

/// The next club chat channel change on an AS connection, other `NET_NM` skipped: the channel's
/// name and, for a join, the name it shows.
async fn club_channel(conn: &mut Client) -> (String, Option<String>) {
    loop {
        let message = conn.expect(wire::NetNm::TYPE_ID).await;
        match wire::NetNm::from_raw(&message).unwrap().inner() {
            Ok(wire::NetNmInner::ChannelJoin(join)) if join.channel_name.starts_with("|club") => {
                return (join.channel_name, join.channel_class);
            }
            Ok(wire::NetNmInner::NmChannelLeft(left)) => return (left.channel_name, None),
            _ => {}
        }
    }
}

/// The next player's line on an AS connection, its sender, text and channel; other `NET_NM`
/// skipped.
async fn said(conn: &mut Client) -> (String, String, String) {
    loop {
        let message = conn.expect(wire::NetNm::TYPE_ID).await;
        if let Some(line) = parse_player_line(&message) {
            return (line.sender, line.text, line.channel);
        }
    }
}

/// A sets the Member rank's permission `p` of `club` `on`, then its Listen off and on: B's
/// channel leave and join tell that the change is in.
async fn member_permission(a: &mut Player, b: &mut Player, club: i64, (p, on): (i64, u64)) {
    for (p, on) in [(p, on), (25, 0), (25, 1)] {
        let params = [
            Param::Int64(club),
            Param::Int(3),
            Param::Int(p),
            Param::Uint(on),
        ];
        a.world
            .send(&window(a.entity, "SetRankPermission", &params))
            .await;
    }
    let channel = club_channel_name(libretrv_world::clubs::ClubId(club));
    assert_eq!(club_channel(&mut b.as_conn).await, (channel.clone(), None));
    assert_eq!(club_channel(&mut b.as_conn).await.0, channel);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_club_line_reaches_members_with_listen() {
    let harness = Harness::start_with(Options {
        prepare: Some(Box::new(seed)),
        ..Options::default()
    })
    .await;
    let mut a = enter(&harness, GLYPH_A, EMAIL_A, 65).await;
    let (club, _) = club_state(&mut a.as_conn).await;
    let channel = club_channel_name(libretrv_world::clubs::ClubId(club));
    let shown = (channel.clone(), Some("Zq Crew".to_owned()));
    assert_eq!(club_channel(&mut a.as_conn).await, shown);

    // B joins the club, and with it its channel.
    let mut b = enter(&harness, GLYPH_B, EMAIL_B, 66).await;
    let invite = wire::ClubCommand {
        word: Some(4),
        rest: Some(libretrv_codec::Secret::new("zqb Zq Crew".to_owned())),
        ..wire::ClubCommand::default()
    };
    a.as_conn.send(&session_data(invite)).await;
    club_state(&mut b.as_conn).await;
    let accept = wire::ClubInviteAccept {
        unknown_0: Some(2),
        unknown_1: Some(club),
        ..wire::ClubInviteAccept::default()
    };
    b.as_conn.send(&session_data(accept)).await;
    assert_eq!(club_channel(&mut b.as_conn).await, shown);

    // A's line reaches B on the club's channel, and comes back to A.
    a.as_conn.send(&chat_line_on("hello crew", &channel)).await;
    let heard = ("Zqa".to_owned(), "hello crew".to_owned(), channel.clone());
    assert_eq!(said(&mut b.as_conn).await, heard);
    assert_eq!(said(&mut a.as_conn).await, heard);

    // Without Speak, B's line goes nowhere; given Speak again, the same line goes, no repeat
    // of one never relayed (`crate::chat_spam`).
    member_permission(&mut a, &mut b, club, (2, 0)).await;
    b.as_conn.send(&chat_line_on("hi crew", &channel)).await;
    loop {
        let message = b.as_conn.expect(wire::NetNm::TYPE_ID).await;
        assert_eq!(parse_player_line(&message), None, "B's line went");
        if let Some(text) = libretrvd::reading::parse_system_line(&message) {
            assert_eq!(text, "$ClubCommand_InsufficientPrivileges");
            break;
        }
    }
    member_permission(&mut a, &mut b, club, (2, 1)).await;
    b.as_conn.send(&chat_line_on("hi crew", &channel)).await;
    let heard = ("Zqb".to_owned(), "hi crew".to_owned(), channel.clone());
    assert_eq!(said(&mut a.as_conn).await, heard);
    assert_eq!(said(&mut b.as_conn).await, heard);

    // A Member's rank loses Listen: B is taken out of the channel and hears A no more.
    let deaf = [
        Param::Int64(club),
        Param::Int(3),
        Param::Int(25),
        Param::Uint(0),
    ];
    a.world
        .send(&window(a.entity, "SetRankPermission", &deaf))
        .await;
    assert_eq!(club_channel(&mut b.as_conn).await, (channel.clone(), None));
    a.as_conn.send(&chat_line_on("anyone?", &channel)).await;
    assert_eq!(said(&mut a.as_conn).await.1, "anyone?");
    // B's next line is the answer to its own later request: no club line came before it.
    let unserved = wire::ClubCommand {
        word: Some(9),
        ..wire::ClubCommand::default()
    };
    b.as_conn.send(&session_data(unserved)).await;
    loop {
        let message = b.as_conn.expect(wire::NetNm::TYPE_ID).await;
        assert_eq!(parse_player_line(&message), None, "B heard a club line");
        if let Some(text) = libretrvd::reading::parse_system_line(&message) {
            assert_eq!(text, "$ClubCommand_PlatformNotSupported");
            break;
        }
    }
}

/// [`seed`], A's vault club, and A's club "Zq Closed", which blocked B.
fn two_clubs(store: &mut Store) {
    seed(store);
    let made = [(1, "Zq Vault"), (0, "Zq Closed")].map(|(kind, name)| {
        let new = NewClub {
            name: name.to_owned(),
            kind,
            creator: AccountId(1),
            primary: false,
            position: 1,
            joined_at: 1_000,
            template: 2,
        };
        store.clubs().create(Actor::server(), &new).unwrap().club.id
    });
    let block = libretrv_store::ClubChange::Block {
        club: made[1],
        account: AccountId(2),
    };
    store
        .clubs()
        .write(Actor::server(), None, &[block])
        .unwrap();
}

/// `player`'s world change from the world of kind `from` to a club's of kind `to`, into which it
/// then logs in; the new world's definition.
async fn into_club_world(player: &mut Session, from: u32, to: u32) -> WorldDefinition {
    let wait = std::time::Duration::from_secs(30);
    let transfer = player
        .wait_for_event(wait, |event| matches!(event, Event::WorldTransfer { .. }))
        .await
        .unwrap();
    let scenario = match to {
        15 => libretrv_world::club_world::VAULT_SCENARIO,
        _ => libretrv_world::club_world::CLUB_SCENARIO,
    };
    let portal_key = scenario.portal_key.to_owned();
    let (from_kind, to_kind) = (Some(from), Some(to));
    let expected = Event::WorldTransfer {
        from_kind,
        to_kind,
        hub: None,
        portal_key,
    };
    assert_eq!(transfer, expected);
    let changed = |event: &Event| matches!(event, Event::WorldChanged { .. });
    player.wait_for_event(wait, changed).await.unwrap();
    player.login().await.unwrap();
    assert_eq!(player.world_kind(), Some(to));
    libretrvd::reading::parse_world_data(player.world_data().unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_club_world_is_entered_from_the_window() {
    let harness = Harness::start_with(Options {
        prepare: Some(Box::new(two_clubs)),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;
    let clubs: Vec<ClubSummary> = admin.call_as(&Request::ClubList).await.unwrap();
    let of = |name: &str| {
        let club = clubs.iter().find(|club| club.name == name).unwrap();
        let world = i64::try_from(club.world.0).unwrap();
        (i64::try_from(club.id).unwrap(), world)
    };
    let (club, world) = of("Zq Crew");
    let ((vault, vault_world), (_, closed_world)) = (of("Zq Vault"), of("Zq Closed"));
    let wire = libretrvd::protocol::wire_world_id;

    // B is no member: refused the vault club's world, its members' alone, and Zq Closed's, whose
    // club blocked it, each with its code, and it stays in the hub.
    let mut b = login(&harness, GLYPH_B).await;
    let wait = std::time::Duration::from_secs(30);
    let answer = |event: &Event| {
        matches!(
            event,
            Event::WorldChangeRefused { .. } | Event::WorldTransfer { .. }
        )
    };
    let refusals = [
        (vault_world, libretrvd::protocol::WORLD_NOT_FOUND),
        (closed_world, libretrvd::protocol::WORLD_BLOCKED),
    ];
    for (to, code) in refusals {
        b.join_club_world(wire(to)).await.unwrap();
        let refused = b.wait_for_event(wait, answer).await.unwrap();
        assert_eq!(refused, Event::WorldChangeRefused { code });
    }
    // Zq Crew's it enters as a visitor: served on this first entry, a Home world named as its
    // club, of template 2's land and sea.
    b.join_club_world(wire(world)).await.unwrap();
    let definition = into_club_world(&mut b, 10, 11).await;
    assert_eq!((definition.club, definition.scenario.mode), (club, 11));

    // A, its Master, enters it too.
    let mut a = login(&harness, GLYPH_A).await;
    a.join_club_world(wire(world)).await.unwrap();
    let definition = into_club_world(&mut a, 10, 11).await;
    assert_eq!((definition.club, definition.scenario.mode), (club, 11));
    assert_eq!(definition.name, "Zq Crew");
    assert_eq!(definition.scenario.hex_size, [75.0; 2]);
    assert_eq!(a.world_id(), Some(wire(world)));

    // And on into the vault club's world: a Storage world, the official vault's seven objects
    // standing on its island.
    a.join_club_world(wire(vault_world)).await.unwrap();
    let definition = into_club_world(&mut a, 11, 15).await;
    assert_eq!((definition.club, definition.scenario.mode), (vault, 15));
    assert_eq!(definition.scenario.hex_size, [375.0; 2]);
    let mut store = Store::open(&harness.db_path).unwrap();
    let placed = store.objects().list(libretrv_store::WorldId(vault_world));
    let placed: Vec<String> = placed.unwrap().into_iter().map(|o| o.path).collect();
    let data = libretrv_world::data::Data::builtin();
    let objects = &data.clubs().vault_objects;
    assert_eq!(objects.len(), 7);
    for object in objects {
        assert!(placed.contains(&object.prefab), "{placed:?}");
    }
    a.close().await;
    b.close().await;
}

/// [`accounts`], A's club, and B's like of its world.
fn liked_club(store: &mut Store) {
    accounts(store);
    let club = NewClub {
        name: "Zq Crew".to_owned(),
        kind: 0,
        creator: AccountId(1),
        primary: true,
        position: 0,
        joined_at: 1_000,
        template: 2,
    };
    let made = store.clubs().create(Actor::server(), &club).unwrap();
    store
        .likes()
        .like(AccountId(2), made.club.world, 1_000)
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_liked_club_world_is_requested_by_its_id_and_shows_its_like() {
    let harness = Harness::start_with(Options {
        prepare: Some(Box::new(liked_club)),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;
    let clubs: Vec<ClubSummary> = admin.call_as(&Request::ClubList).await.unwrap();
    let crew = clubs.iter().find(|club| club.name == "Zq Crew").unwrap();
    let world = i64::try_from(crew.world.0).unwrap();
    let world = libretrvd::protocol::wire_world_id(world);

    // B, in the hub, asks for the club's world by its id (`RequestSpecificWorld` on its own
    // 0x2F0) and goes there, a visitor; the world's definition shows B's like.
    let mut b = login(&harness, GLYPH_B).await;
    let request = libretrv_client::NetEvent {
        name: "RequestSpecificWorld".to_owned(),
        params: vec![Param::Int64(world)],
        constant: Some(376),
    };
    b.send_net_event(&request).await.unwrap();
    into_club_world(&mut b, 10, 11).await;
    assert_eq!(b.world_id(), Some(world));
    let data = wire::WorldData::from_raw(b.world_data().unwrap()).unwrap();
    let class = libretrvd::protocol::WORLD_DEFINITION_CLASS;
    let definition = ObjectView::parse(class, &data.world).unwrap();
    assert_eq!(definition.get(0, 11), Some(Val::Int(1)));
    b.close().await;
}
