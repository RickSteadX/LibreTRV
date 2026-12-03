//! Club worlds built by rank: a member builds by its
//! rank's permissions and the zone's mask, a vault club's world takes no edit, the destroyers act
//! only in club worlds and the harvester everywhere but there. And the club's chests: one
//! storage the whole club shares, opened by rank.

use std::sync::RwLock;

use libretrv_content::tables::{BlockConverter, MeleeShape};
use libretrv_entity::{ComponentView, Val};
use libretrv_store::{ClubId, MemberRow, NewClub};
use libretrv_world::attack::converter_tool;
use libretrv_world::club_world::ClubTemplate;
use libretrv_world::clubs::{Book, ClubType, Command, zone_masks};
use libretrv_world::{EditRejection, RejectReason, WorldError};

use super::*;

/// The players of [`clubs_fixture`]: the Master, a Member and a Captain of both clubs.
const MASTER: u64 = 1;
const MEMBER: u64 = 2;
const CAPTAIN: u64 = 3;

/// A host with a club and a vault club of three accounts, Master, Member and Captain (sessions
/// [`MASTER`], [`MEMBER`] and [`CAPTAIN`]), its book shared and both worlds served: the club,
/// its world and the vault club's world.
fn clubs_fixture() -> (Fixture, [AccountId; 3], ClubId, WorldId, WorldId) {
    clubs_fixture_over(tables::placeholder())
}

/// [`clubs_fixture`] over `content`.
fn clubs_fixture_over(
    content: Arc<libretrv_world::WorldContent>,
) -> (Fixture, [AccountId; 3], ClubId, WorldId, WorldId) {
    // The hub's community chest service, which a club's world's chest services are built on.
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = Arc::new(entry.with_service(35, "gmworldinventory"));
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let accounts = ["Zqmaster", "Zqmember", "Zqcaptain"].map(|name| f.account(name));
    let made = [(0, "Zq Crew"), (1, "Zq Vault")].map(|(kind, name)| {
        let new = NewClub {
            name: name.to_owned(),
            kind,
            creator: accounts[0],
            primary: kind == 0,
            position: i64::from(kind),
            joined_at: 1_000,
            template: 1,
        };
        let club = f.store.clubs().create(Actor::server(), &new).unwrap().club;
        let members = [(accounts[1], 3), (accounts[2], 4)].map(|(account, rank)| {
            libretrv_store::ClubChange::Member(MemberRow {
                club: club.id,
                account,
                name: None,
                rank,
                joined_at: 1_000,
                join_chat: true,
                position: i64::from(kind),
                primary: kind == 0,
            })
        });
        let server = Actor::server();
        f.store.clubs().write(server, None, &members).unwrap();
        (club.id, club.world)
    });
    let data = f.host.registry().content().data.clubs().clone();
    let book = Book::load(&mut f.store, data).unwrap();
    f.host.set_clubs(Arc::new(RwLock::new(book)));
    for (club, _) in made {
        f.host.serve_club_world(&mut f.store, club).unwrap();
    }
    let [(club, world), (_, vault)] = made;
    (f, accounts, club, world, vault)
}

/// `account`'s player of `session` joins `world`, as [`Fixture::join`] the hub; what it is sent.
fn join_in(f: &mut Fixture, world: WorldId, session: u64, account: AccountId) -> OutboxReader {
    let (outbox, reader) = outbox();
    let (map, map_reader) = map_outbox();
    f.maps.insert(session, map_reader);
    let entity = 40 + session;
    let join = Join {
        world,
        session: SessionId(session),
        account,
        entity: EntityId(entity),
        outbox,
        map: Some(map),
        seat: Seat::Client,
        embedded: (1..=f.host.entry.embedded_entities() as u64)
            .map(|n| entity * 1000 + n)
            .collect(),
        shown_name: None,
        clock: None,
        started: None,
    };
    f.host.join(&mut f.store, join).unwrap();
    f.host.client_loaded(SessionId(session));
    reader
}

/// The cell `dx` blocks east of `world`'s spawn, on its ground, and the cell under it.
fn beside_spawn(f: &Fixture, world: WorldId, dx: i32) -> (BlockPos, BlockPos) {
    let spawn = f.host.registry().instance(world).unwrap().spawn();
    let [x, y, z] = [spawn.x, spawn.y, spawn.z].map(|v| v.floor() as i32);
    (BlockPos::new(x + dx, y, z), BlockPos::new(x + dx, y - 1, z))
}

/// `session`'s placement of a block at `pos`: `Ok`, or why it was refused.
fn place(f: &mut Fixture, session: u64, pos: BlockPos) -> Result<(), RejectReason> {
    let content = Arc::clone(f.host.registry().content());
    let block = Block::Palette(content.blocks.ids_of_path(tables::PLACEHOLDER_BLOCKS[3])[0]);
    match f.host.edit_block(SessionId(session), pos, block) {
        Ok(_) => Ok(()),
        Err(WorldError::EditRejected(EditRejection { reason, .. })) => Err(reason),
        Err(other) => panic!("not an edit's refusal: {other}"),
    }
}

/// `actor`'s club request, as the club service makes it: the book's plan, the store, the book.
fn ask(f: &mut Fixture, actor: AccountId, command: Command) {
    let clubs = Arc::clone(f.host.clubs.as_ref().unwrap());
    let plan = clubs.read().unwrap().plan(actor, command, 2_000).unwrap();
    let server = Actor::server();
    f.store
        .clubs()
        .write(server, plan.by, &plan.changes)
        .unwrap();
    clubs.write().unwrap().apply(&plan);
}

/// Whether `world` holds a block at `pos`.
fn solid(f: &Fixture, world: WorldId, pos: BlockPos) -> bool {
    let instance = f.host.registry().instance(world).unwrap();
    instance
        .cell_at(pos, false)
        .is_some_and(|cell| cell.is_solid())
}

/// A club's and a vault club's world entry send every column their manifest lists, each the
/// world's own ground. The real client waits at "Entering World" for every listed column (FACT,
/// docs/research/protocol-map/world.md section 2.4); it stayed at 1 % when all 64 went out as
/// stubs nothing filled (the rig, 2026-12-03).
#[test]
fn a_club_worlds_entry_sends_every_column_its_manifest_lists() {
    use crate::world::content::EntryContext;

    let (mut f, [master, ..], _, world, vault) = clubs_fixture();
    for world in [world, vault] {
        // The entry trvd serves the world with (`crate::world::adventure_entry`): the manifest of
        // the columns around its spawn, then a stub of each, which the world host fills.
        let instance = f.host.registry().instance(world).unwrap();
        let kind = instance.kind();
        let spawn = instance.spawn();
        let [x, y, z] = [spawn.x, spawn.y, spawn.z].map(|v| v.floor() as i32);
        let origins = columns::adventure_entry([x, z]);
        let entry = f.host.entry.adventure(wire::WorldData::default(), &origins);
        let at = EntryContext::new(world.0, "club", kind, master.0, 9, 41, [x, y, z]);
        // As the map-data connection sends it (`crate::world::mapdata::serve`).
        let messages = entry.map_data_messages(&at);
        let mut sent = f.host.entry_map_data(world, EntityId(41), messages);
        assert_eq!(columns::drop_stubs(&mut sent), 0, "{kind}");
        let instance = f.host.registry().instance(world).unwrap();
        let ground = |&origin: &[i32; 2]| {
            let column = instance.entry_column(origin, false).unwrap().unwrap();
            protocol::encoded_column(&column)
        };
        let sent: Vec<&RawMessage> = (sent.iter())
            .filter(|message| message.type_id == wire::WorldMapData::TYPE_ID)
            .collect();
        let made: Vec<RawMessage> = origins.iter().map(ground).collect();
        assert_eq!(sent, made.iter().collect::<Vec<_>>(), "{kind}");
        // The columns libretrv-world counts as held at the join are those.
        let set = instance.column_terrain().and_then(|terrain| terrain.set());
        let mut listed = origins.clone();
        listed.sort_unstable();
        assert_eq!(set.unwrap().entry_origins(), listed, "{kind}");
    }
}

#[test]
fn a_club_world_lets_its_ranks_build() {
    let (mut f, [master, member, _], club, world, vault) = clubs_fixture();
    join_in(&mut f, world, MEMBER, member);
    let (at, _) = beside_spawn(&f, world, 3);
    // A Member builds: its rank holds Modify and ZoneRestrictLow, the zone the default's.
    assert_eq!(place(&mut f, MEMBER, at), Ok(()));
    // Its rank's Modify taken, it builds nowhere (FACT, the build mask without Modify is 0x40).
    let modify = libretrv_world::clubs::Permission::Modify.id();
    let taken = Command::SetRankPermission {
        club,
        rank: 3,
        permission: modify,
        on: false,
    };
    ask(&mut f, master, taken);
    let next = BlockPos::new(at.x + 1, at.y, at.z);
    assert_eq!(place(&mut f, MEMBER, next), Err(RejectReason::Club));
    // The Master in the vault club's world: nothing there takes an edit.
    join_in(&mut f, vault, MASTER, master);
    let (in_vault, _) = beside_spawn(&f, vault, 6);
    assert!(place(&mut f, MASTER, in_vault).is_err());
}

#[test]
fn a_restricted_zone_keeps_lower_ranks_out() {
    let (mut f, [master, member, captain], club, world, vault) = clubs_fixture();
    join_in(&mut f, world, MEMBER, member);
    join_in(&mut f, world, CAPTAIN, captain);
    let (at, _) = beside_spawn(&f, world, 3);
    // The zone the cell is in, as the client finds it on the world's grid.
    let data = f.host.registry().content().data.clubs().clone();
    let grid = ClubTemplate::of(&data, 1).unwrap().zone_grid(club);
    let zone = grid.cell_at(at.x as f32 + 0.5, at.z as f32 + 0.5).key();
    let expert = zone_masks::EXPERT;
    let restrict = Command::RestrictZone {
        club,
        zone,
        mask: expert,
    };
    ask(&mut f, master, restrict);
    // A zone no club world has is refused, so the records stay as few as the world's hexes.
    let far = libretrv_world::zones::Hex::new(0, -20_000).key();
    let beyond = Command::RestrictZone {
        club,
        zone: far,
        mask: expert,
    };
    let book = f.host.clubs.as_ref().unwrap().read().unwrap();
    assert!(book.plan(master, beyond, 2_000).is_err());
    drop(book);
    // Expert: a Member's mask (0x41) misses 0x80, a Captain's (0xC1) holds it.
    assert_eq!(place(&mut f, MEMBER, at), Err(RejectReason::Club));
    assert_eq!(place(&mut f, CAPTAIN, at), Ok(()));
    // The world's worldpermissions shows the record, f0 and f1 written.
    let record = |body: &[u8], key: u32| {
        let view = ComponentView::parse(0xE4, body).unwrap();
        let Some(Val::Map(zones)) = view.get(0, 4) else {
            panic!("no zone records");
        };
        let found = zones
            .into_iter()
            .find(|(found, _)| *found == u64::from(key));
        let Some((_, Val::Obj(record))) = found else {
            panic!("no record of the zone");
        };
        [0, 1].map(|num| record.get(0, num).cloned())
    };
    let shown = f.host.world_permissions(SessionId(MEMBER)).unwrap();
    let expert = i64::from(expert);
    assert_eq!(
        record(&shown, zone),
        [Some(Val::Int(1)), Some(Val::Int(expert))]
    );
    // A vault club's world shows every zone closed to everyone.
    join_in(&mut f, vault, MASTER, master);
    let shown = f.host.world_permissions(SessionId(MASTER)).unwrap();
    let nobody = i64::from(zone_masks::NOBODY.cast_signed());
    assert_eq!(
        record(&shown, zone),
        [Some(Val::Int(1)), Some(Val::Int(nobody))]
    );
}

/// A zone restricted by account (`SetZoneRestrictType` 0) takes the builds of the accounts its
/// club named (`SetZoneRestrictPlayer` Modify) whatever their rank, and refuses the others, a
/// Captain whose rank would build there by rank among them (FACT `FUN_1407ce160`). The world's
/// `worldpermissions` shows the zone ByAccount with its builder's record, bit 0 set.
#[test]
fn a_by_account_zone_lets_a_build_and_refuses_b() {
    let (mut f, [master, member, captain], club, world, _) = clubs_fixture();
    join_in(&mut f, world, MEMBER, member);
    join_in(&mut f, world, CAPTAIN, captain);
    let (at, _) = beside_spawn(&f, world, 3);
    let data = f.host.registry().content().data.clubs().clone();
    let grid = ClubTemplate::of(&data, 1).unwrap().zone_grid(club);
    let zone = grid.cell_at(at.x as f32 + 0.5, at.z as f32 + 0.5).key();
    let by_account = Command::SetZoneRestrictType {
        club,
        zone,
        by_account: true,
    };
    ask(&mut f, master, by_account);
    let builder = Command::SetZoneBuilder {
        club,
        zone,
        target: member,
        on: true,
    };
    ask(&mut f, master, builder);
    assert_eq!(place(&mut f, CAPTAIN, at), Err(RejectReason::Club));
    assert_eq!(place(&mut f, MEMBER, at), Ok(()));
    // A non-member is no builder the client could name.
    let stranger = f.account("Zqstranger");
    let refused = Command::SetZoneBuilder {
        club,
        zone,
        target: stranger,
        on: true,
    };
    let book = f.host.clubs.as_ref().unwrap().read().unwrap();
    let plan = book.plan(master, refused, 2_000);
    assert_eq!(
        plan,
        Err(libretrv_world::clubs::ClubRefusal::TargetNotMember)
    );
    drop(book);

    let shown = f.host.world_permissions(SessionId(MEMBER)).unwrap();
    let view = ComponentView::parse(0xE4, &shown).unwrap();
    let Some(Val::Map(zones)) = view.get(0, 4) else {
        panic!("no zone records");
    };
    let (_, Val::Obj(record)) = zones
        .iter()
        .find(|(key, _)| *key == u64::from(zone))
        .unwrap()
    else {
        panic!("not a record");
    };
    assert_eq!(record.get(0, 0), Some(&Val::Int(0)), "ByAccount");
    let Some(Val::Map(builders)) = record.get(0, 2) else {
        panic!("no builders");
    };
    let (key, Val::Obj(builder)) = &builders[0] else {
        panic!("not a builder record");
    };
    assert_eq!((builders.len(), *key), (1, member.0 as u64));
    assert_eq!(builder.get(0, 1), Some(&Val::Int(1)), "bit 0, Modify");
}

#[test]
fn destroyers_break_blocks_only_in_club_worlds() {
    let (mut f, [master, member, _], _, world, _) = clubs_fixture();
    // The block under the rider's feet, wide open to any hardness; the destroyer's lists and the
    // harvester's as the install's (FACT, design F22).
    let converter = |refused: &[i64]| BlockConverter {
        hardness: [0, 100_000],
        refused_flags: 2,
        shape: MeleeShape::Box { size: [1.0; 3] },
        offset: [0.0, -0.5, 0.0],
        period: 1.0 / 60.0,
        refused: refused.to_vec(),
        allowed: Vec::new(),
    };
    let destroyer = converter(&[0, 1, 10, 12, 13, 14, 20, 100, 17]);
    let harvester = converter(&[11, 17]);
    let ride = |f: &mut Fixture, session: u64, converter: &BlockConverter| {
        let world = f.host.registry().world_of(SessionId(session)).unwrap();
        let from = f.host.registry().instance(world).unwrap();
        let from = from.player(SessionId(session)).unwrap().position;
        let reach = AttackReach::Converter {
            converter: converter.clone(),
            from,
            seconds: 0.0,
            yaw: 0.0,
        };
        f.host.hit_by(
            SessionId(session),
            reach,
            converter_tool(100_000),
            Instant::now(),
        );
    };
    // The hub, past its plaza: the destroyer breaks nothing, the harvester does.
    let alice = f.account("Zqalice");
    f.join(4, alice, 44);
    f.step(4, [40.0, 0.0, 0.0]);
    let hub = f.hub;
    let spawn = f.spawn;
    let under = [spawn[0] + 40.0, spawn[1] - 1.0, spawn[2]].map(|v| v.floor() as i32);
    let under = BlockPos::new(under[0], under[1], under[2]);
    assert!(solid(&f, hub, under));
    ride(&mut f, 4, &destroyer);
    assert!(solid(&f, hub, under), "a destroyer in the hub");
    ride(&mut f, 4, &harvester);
    assert!(!solid(&f, hub, under), "the harvester in the hub");
    // The club's world: the harvester takes nothing; the destroyer needs Bomb (the Master's, not
    // a Member's; ours) and breaks the block then.
    join_in(&mut f, world, MEMBER, member);
    let (_, under) = beside_spawn(&f, world, 0);
    ride(&mut f, MEMBER, &destroyer);
    assert!(solid(&f, world, under), "a Member's destroyer");
    join_in(&mut f, world, MASTER, master);
    ride(&mut f, MASTER, &harvester);
    assert!(solid(&f, world, under), "the harvester in a club world");
    ride(&mut f, MASTER, &destroyer);
    assert!(!solid(&f, world, under), "the Master's destroyer");
}

#[test]
fn a_club_chest_is_shared_by_rank() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_world::chests::{CLUB_CHESTS, ChestError, ChestMove};
    use libretrv_world::clubs::Permission;
    use libretrv_world::inventory::ContainerKind;

    const POTION: &str = "item/zq_potion";
    let items = ItemCatalog::from_items(vec![ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(POTION)
    }]);
    let content = Arc::new(Arc::unwrap_or_clone(tables::placeholder()).with_items(items));
    let (mut f, [master, member, captain], club, world, _) = clubs_fixture_over(content);
    let mut to_member = join_in(&mut f, world, MEMBER, member);
    let mut to_captain = join_in(&mut f, world, CAPTAIN, captain);
    // A Member places a Club Chest beside the spawn.
    let (at, _) = beside_spawn(&f, world, 2);
    let path = CLUB_CHESTS[0];
    (f.host.registry)
        .place_object(&mut f.store, SessionId(MEMBER), path, at, 0)
        .unwrap();
    let placed = |f: &Fixture, world| {
        let instance = f.host.registry().instance(world).unwrap();
        let chest = instance.objects().find(|object| object.path == path);
        let chest = chest.and_then(|object| object.entity).unwrap();
        let [(_, service), _] = instance.club_chest_services().unwrap();
        (chest, service.0)
    };
    let (chest, service) = placed(&f, world);
    let grant = [libretrv_world::ItemStack::new(POTION, 5)];
    (f.host)
        .grant_items(
            &mut f.store,
            Actor::server(),
            "test",
            member,
            &grant,
            "test",
        )
        .unwrap();
    // What the service's 0x1A6 holds in `frames`: its slots' counts and its officer flag.
    let shown = |frames: &[RawMessage]| -> Vec<(Vec<i64>, bool)> {
        let updates = frames.iter().filter(|m| {
            m.type_id == wire::WorldEntityUpdate::TYPE_ID
                && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(service))
        });
        let body = |m: &RawMessage| {
            let run = m.field(1)?.value.as_bytes()?;
            let update = libretrv_entity::UpdateView::parse(run).ok()?;
            Some(update.component(0x1A6)?.body().to_vec())
        };
        let read = |body: Vec<u8>| {
            let view = ComponentView::parse(0x1A6, &body).ok()?;
            let Some(Val::List(slots)) = view.get(0, 0) else {
                return None;
            };
            let counts = (slots.iter()).map(|slot| match slot {
                Val::Obj(slot) => match slot.get(0, 1) {
                    Some(Val::Int(count)) => *count,
                    _ => 0,
                },
                _ => 0,
            });
            Some((counts.collect(), view.get(2, 0) == Some(Val::Bool(true))))
        };
        updates.filter_map(body).filter_map(read).collect()
    };
    let open = |f: &mut Fixture, session: u64, chest: EntityId| {
        let subject = i64::try_from(chest.0).unwrap();
        f.host
            .world_interaction(&mut f.store, SessionId(session), subject, 7);
    };
    // The Captain opens it: the club chest's service, empty at the club's size, no officer's.
    drain(&mut to_captain);
    open(&mut f, CAPTAIN, chest);
    let size = f
        .host
        .registry()
        .content()
        .data
        .clubs()
        .chest_size(ClubType::World);
    assert_eq!(shown(&drain(&mut to_captain)), [(vec![0; size], false)]);
    // The Member deposits through the service; the Captain, who has it open, is told.
    open(&mut f, MEMBER, chest);
    let deposit = ChestMove::Deposit {
        from: ContainerKind::Adventure,
        at: 0,
        count: 3,
        target: None,
    };
    let now = Instant::now();
    (f.host)
        .chest_move(
            &mut f.store,
            SessionId(MEMBER),
            EntityId(service),
            deposit,
            now,
        )
        .unwrap();
    assert!(!drain(&mut to_captain).is_empty(), "the Captain is told");
    let held = |f: &mut Fixture, session: u64, chest| {
        let found = (f.host.registry).chest(&mut f.store, SessionId(session), chest);
        found
            .unwrap()
            .map(|(_, held)| held.get(0).map(|slot| slot.count))
    };
    assert_eq!(held(&mut f, CAPTAIN, chest), Some(Some(3)));
    // Its rank's ClubChest taken, the Member is refused, and shown nothing.
    let taken = Command::SetRankPermission {
        club,
        rank: 3,
        permission: Permission::ClubChest.id(),
        on: false,
    };
    ask(&mut f, master, taken);
    let withdraw = ChestMove::Withdraw {
        at: 0,
        count: 1,
        to: ContainerKind::Adventure,
        target: None,
    };
    let refused = f.host.chest_move(
        &mut f.store,
        SessionId(MEMBER),
        EntityId(service),
        withdraw,
        now,
    );
    assert!(matches!(refused, Err(ChestError::Rank)), "{refused:?}");
    assert_eq!(held(&mut f, MEMBER, chest), None);
    // The Captain takes one: the Member, who had the chest open, is told nothing of it.
    drain(&mut to_member);
    let take = ChestMove::Withdraw {
        at: 0,
        count: 1,
        to: ContainerKind::Adventure,
        target: None,
    };
    (f.host)
        .chest_move(
            &mut f.store,
            SessionId(CAPTAIN),
            EntityId(service),
            take,
            now,
        )
        .unwrap();
    let on_service = |m: &RawMessage| {
        m.type_id == wire::WorldEntityUpdate::TYPE_ID
            && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(service))
    };
    assert!(!drain(&mut to_member).iter().any(on_service));
    // A restart: the world unloaded with nobody in it, served again; the chest keeps the slot.
    f.host.leave(&mut f.store, SessionId(MEMBER));
    f.host.leave(&mut f.store, SessionId(CAPTAIN));
    let later = Instant::now() + Duration::from_secs(1);
    let ended = f.host.end_idle_clubs(&mut f.store, later, Duration::ZERO);
    assert!(ended.contains(&world), "{ended:?}");
    f.host.serve_club_world(&mut f.store, club).unwrap();
    join_in(&mut f, world, CAPTAIN, captain);
    let (chest, _) = placed(&f, world);
    assert_eq!(held(&mut f, CAPTAIN, chest), Some(Some(2)));
}

/// A club chest's withdrawal not flushed yet, then a move between owners: the
/// move's one commit writes the club's storage with the players' rows, so that after a
/// crash (nothing flushed) the potions are with their new owner alone, not in the chest too.
#[test]
fn a_club_chest_take_then_a_trade_duplicates_nothing() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_store::MovedStack;
    use libretrv_world::chests::{CLUB_CHESTS, ChestMove};
    use libretrv_world::inventory::ContainerKind;

    const POTION: &str = "item/zq_potion";
    const BAG: ContainerKind = ContainerKind::Adventure;
    let items = ItemCatalog::from_items(vec![ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(POTION)
    }]);
    let content = Arc::new(Arc::unwrap_or_clone(tables::placeholder()).with_items(items));
    let (mut f, [_, member, captain], club, world, _) = clubs_fixture_over(content);
    join_in(&mut f, world, MEMBER, member);
    join_in(&mut f, world, CAPTAIN, captain);
    let (at, _) = beside_spawn(&f, world, 2);
    (f.host.registry)
        .place_object(&mut f.store, SessionId(MEMBER), CLUB_CHESTS[0], at, 0)
        .unwrap();
    let (chest, service) = {
        let instance = f.host.registry().instance(world).unwrap();
        let chest = instance.objects().find(|o| o.path == CLUB_CHESTS[0]);
        let [(_, service), _] = instance.club_chest_services().unwrap();
        (chest.and_then(|o| o.entity).unwrap(), service)
    };
    let grant = [libretrv_world::ItemStack::new(POTION, 3)];
    (f.host)
        .grant_items(
            &mut f.store,
            Actor::server(),
            "test",
            member,
            &grant,
            "test",
        )
        .unwrap();
    let subject = i64::try_from(chest.0).unwrap();
    f.host
        .world_interaction(&mut f.store, SessionId(MEMBER), subject, 7);
    let now = Instant::now();
    let deposit = ChestMove::Deposit {
        from: BAG,
        at: 0,
        count: 3,
        target: None,
    };
    (f.host)
        .chest_move(&mut f.store, SessionId(MEMBER), service, deposit, now)
        .unwrap();
    f.host.registry.flush_all(&mut f.store).unwrap();
    assert_eq!(
        f.store.club_chest_items().load(club, false).unwrap().len(),
        1
    );
    // Taken back out, noted and not flushed: the store's chest still holds the potions.
    let withdraw = ChestMove::Withdraw {
        at: 0,
        count: 3,
        to: BAG,
        target: None,
    };
    (f.host)
        .chest_move(&mut f.store, SessionId(MEMBER), service, withdraw, now)
        .unwrap();
    assert_eq!(
        f.store.club_chest_items().load(club, false).unwrap().len(),
        1
    );

    // The Member gives the three to the Captain, one commit.
    let (items, ids) = (
        f.host.registry().content().items.clone(),
        f.host.registry().entity_ids().clone(),
    );
    let slot = {
        let held = f.host.registry().inventory(SessionId(MEMBER)).unwrap();
        let mut found = held
            .items()
            .filter(|(kind, _, s)| *kind == BAG && s.item.prefab == POTION);
        found.next().map(|(_, at, _)| at).unwrap()
    };
    let gave = [MovedStack {
        prefab: POTION.into(),
        count: 3,
        data: None,
    }];
    f.host
        .registry
        .commit_held(
            &mut f.store,
            &[SessionId(MEMBER), SessionId(CAPTAIN)],
            |sides| {
                let [giver, taker] = sides else {
                    unreachable!("two sides")
                };
                let given = giver.take(BAG, slot, 3)?;
                let taken = taker.add(&grant[0], &items, &ids, 0)?;
                Ok(vec![given, taken])
            },
            |store, held| {
                let gave: [&[MovedStack]; 2] = [&gave, &[]];
                let logged = store.trades().commit(held, [member, captain], gave);
                Ok(logged.map_err(WorldError::from)?)
            },
        )
        .unwrap();
    // A crash: nothing flushed. The store holds the three once, the Captain's.
    let potions = |f: &mut Fixture, account| -> u32 {
        let rows = f.store.items().load(account).unwrap();
        rows.iter()
            .filter(|r| r.prefab == POTION)
            .map(|r| r.count)
            .sum()
    };
    assert!(
        f.store
            .club_chest_items()
            .load(club, false)
            .unwrap()
            .is_empty()
    );
    assert_eq!((potions(&mut f, member), potions(&mut f, captain)), (0, 3));
}
