//! The Drowned World end to end (notes/water/plan.md D17, gems G29): a puppet in a running trvd
//! on the install's content, `world.dungeons` and `world.dungeon_archive` as startup loads them,
//! the Drowned World served by `world.drowned`'s default, its store on disk so that each world
//! runs on a thread of its own; every step through the code a client's message or a world's tick
//! reaches.
//!
//! 1. From the hub, the atlas's level-6 item's trip: the world made on that visit, on its own
//!    thread while the hub keeps thinking, the puppet arriving on its start ship's beam cell, over
//!    its deck (107, where the client lands at 108.001, OBSERVED; the beam cell is no floor to it).
//! 2. It walks the deck, then goes to the nearest lair, which wakes; its mobs die by its hand (an
//!    admin's kill, each as its hit would kill it) until the lair's quest ends: the lair cleared
//!    and its stars paid.
//! 3. A Large's teleporter takes it to its partner.
//! 4. The level-12 rank portal's trip, then one to each other level, each world arriving over its
//!    deck.
//! 5. Home.
//!
//! Install-gated: `TRV_INSTALL=<a 103-475 install> TRV_DUNGEONS=<the dungeons folder>
//! TRV_DUNGEON_ARCHIVE=<the archive's poi folder> cargo test -p libretrvd --lib drowned_e2e`;
//! without them it prints that it skipped. Each world's making and the hub's thinks meanwhile are
//! printed (`--nocapture`). The worlds run on their own clocks, so every step waits on what the
//! world did, and a wait fails only after [`PATIENCE`] of the host's thinks.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_admin::PuppetAction;
use libretrv_codec::RawField;
use libretrv_frame::FramingKeys;
use libretrv_store::{AccountId, Actor, Store, WorldKind};
use libretrv_world::dungeons::{KitClass, PlacedDungeon, Spot};
use libretrv_world::worlds::{WorldKey, ZoneLevel, adventure2::DROWNED};
use libretrv_world::zones::Hex;
use libretrv_world::{Block, BlockPos, SessionId};

use super::super::WorldHost;
use crate::RunningServer;
use crate::config::Config;
use crate::server::Shared;
use crate::travel::{Destination, atlas_destination, move_puppet, portal_destination};
use crate::world::Instance;
use crate::world::puppets::PuppetSpec;

/// The most of a world's thinks a wait lasts: a minute of an idle machine's, one every 40 ms.
const PATIENCE: u64 = 1_500;

/// The install, `world.dungeons` and `world.dungeon_archive`, or `None` (the run skipped).
fn real() -> Option<[PathBuf; 3]> {
    let read = |name| std::env::var_os(name).map(PathBuf::from);
    let real = [
        read("TRV_INSTALL")?,
        read("TRV_DUNGEONS")?,
        read("TRV_DUNGEON_ARCHIVE")?,
    ];
    real[0].join("manifest.txt").is_file().then_some(real)
}

/// A running trvd as startup makes one of a config naming the install and the two folders, its
/// store in `dir`: its kits, pads and quest marker by startup's loaders, the gem worlds by the
/// config's defaults.
async fn server(dir: &Path, [root, dungeons, archive]: &[PathBuf; 3]) -> RunningServer {
    let text = format!(
        "install: {{path: '{}'}}\nlisten: {{as: ['127.0.0.1:6560'], world: [127.0.0.1]}}\n\
         world:\n  public_world_address: 127.0.0.1\n  entry_content: /unused\n  \
         dungeons: '{}'\n  dungeon_archive: '{}'\n",
        root.display(),
        dungeons.display(),
        archive.display()
    );
    let config = Config::parse(&text, "drowned.yaml").unwrap();
    assert!(config.world.drowned, "the Drowned World on by default");
    let install = crate::startup::SharedInstall::new(&config);
    let kits = crate::startup::load_dungeons(&config, &install).unwrap();
    let pads = crate::startup::load_spawn_shrines(&config).expect("the archive's pads");
    let marker = crate::startup::load_sky_marker(&config).expect("the quest marker");
    let content = crate::world::tables::from_install(root).unwrap();
    crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
        .store_path(dir.join("trvd.db"))
        .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
        .world_content(content)
        .dungeons(kits.expect("the kits"))
        .spawn_shrines(pads)
        .sky_marker(marker)
        .everdark(config.world.everdark)
        .drowned(config.world.drowned)
        .start()
        .await
        .unwrap()
}

/// A puppet of a new account in the hub: its account, id and session.
async fn puppet(shared: &Arc<Shared>, glyph: &'static str) -> (AccountId, u32, SessionId) {
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let allow = move |store: &mut Store| store.accounts().allow(admin, glyph, None).unwrap().id;
    let account = shared.store.call(allow).await.unwrap();
    let spec = PuppetSpec {
        account,
        world: None,
        name: None,
        visible: true,
    };
    let status = shared.puppets.add(shared, spec).await.unwrap();
    let session = SessionId((1 << 48) + u64::from(status.id));
    (account, status.id, session)
}

/// The world `account` plays in.
fn world_of(shared: &Shared, account: AccountId) -> Arc<Instance> {
    let (_, at) = shared.worlds.of_account(account).expect("in a world");
    shared.worlds.get(at.world.id).expect("served")
}

/// `f` on the host of `account`'s world.
async fn on<T: Send + 'static>(
    shared: &Shared,
    account: AccountId,
    f: impl FnOnce(&mut Store, &mut WorldHost) -> T + Send + 'static,
) -> T {
    world_of(shared, account).host.call_world(f).await.unwrap()
}

/// The thinks of `instance`'s host so far.
async fn thinks(instance: &Instance) -> u64 {
    let count = |_: &mut Store, host: &mut WorldHost| host.think_phases().worlds.count;
    instance.host.call_world(count).await.unwrap()
}

/// Waits until `done` holds on `account`'s world host, at most [`PATIENCE`] of its thinks.
async fn until(
    shared: &Shared,
    account: AccountId,
    what: &str,
    done: impl Fn(&mut WorldHost) -> bool + Clone + Send + 'static,
) {
    let instance = world_of(shared, account);
    let first = thinks(&instance).await;
    loop {
        let done = done.clone();
        if matches!(
            instance.host.call_world(move |_, host| done(host)).await,
            Ok(true)
        ) {
            return;
        }
        let spent = thinks(&instance).await - first;
        assert!(spent < PATIENCE, "waited {spent} thinks for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Puppet `id` stands at `at`.
async fn teleport(shared: &Shared, id: u32, [x, y, z]: [f32; 3]) {
    let action = PuppetAction::Teleport { x, y, z };
    shared.puppets.act(id, action).await.unwrap();
}

/// Where puppet `id` stands.
async fn position(shared: &Shared, id: u32) -> [f32; 3] {
    shared.puppets.report(id).await.unwrap().position
}

/// The top solid cell under `at` in `session`'s world, down to the sea floor.
fn deck_under(host: &WorldHost, session: SessionId, [x, y, z]: [f32; 3]) -> Option<i32> {
    let instance = host.registry.instance(host.registry.world_of(session)?)?;
    let [x, z] = [x, z].map(|v| v.floor() as i32);
    (60..=y.floor() as i32)
        .rev()
        .find(|&y| instance.block_at(BlockPos { x, y, z }) != Block::Air)
}

/// The dungeons of `class` about `session`'s player's hex (two rings), nearest first, holding
/// `spot`.
fn dungeons_about(
    host: &WorldHost,
    session: SessionId,
    class: KitClass,
    spot: Spot,
) -> Vec<Arc<PlacedDungeon>> {
    let Some(instance) = (host.registry.world_of(session)).and_then(|w| host.registry.instance(w))
    else {
        return Vec::new();
    };
    let (Some(ground), Some(player)) = (instance.adventure_ground(), instance.player(session))
    else {
        return Vec::new();
    };
    let at = player.position;
    let hex = ground.layout().cell_at(at.x, at.z);
    let hexes = (0..=2).flat_map(|ring| hex.ring(ring));
    // A dragon lair's hex holds it alone, a Large of its own kind.
    let hexes = hexes.filter(|&hex: &Hex| ground.gem_dragon_column(hex).is_none());
    let mut found: Vec<Arc<PlacedDungeon>> = hexes
        .flat_map(|hex| ground.dungeons_of(hex).to_vec())
        .filter(|d| d.class == class && d.spots().iter().any(|(s, _)| *s == spot))
        .collect();
    let away = |d: &Arc<PlacedDungeon>| {
        let [x, _, z] = d.origin;
        (x as f32 - at.x).hypot(z as f32 - at.z)
    };
    found.sort_by(|a, b| away(a).total_cmp(&away(b)));
    found
}

/// Beside the cell `at`, on its floor.
fn beside([x, y, z]: [i32; 3]) -> [f32; 3] {
    [x as f32 + 1.5, y as f32, z as f32 + 0.5]
}

/// Puppet `id`'s trip to `to` (`crate::travel::move_puppet`): the world it lands in, how long
/// the trip took, and the hub's thinks meanwhile (`hub`, with a player in it).
async fn trip(
    shared: &Arc<Shared>,
    (account, id): (AccountId, u32),
    to: Destination,
    hub: &Instance,
) -> (Arc<Instance>, Duration, u64) {
    let before = thinks(hub).await;
    let began = Instant::now();
    move_puppet(shared, id, account, to).await;
    let took = began.elapsed();
    (world_of(shared, account), took, thinks(hub).await - before)
}

/// Checks the Drowned World of `level` that `account`'s puppet `id` arrived in: its name, its
/// kind, the arrival one over the start ship's beam cell (y 131 over the plug at 101: the OBSERVED
/// entry snapshots, 128.46 falling at 11.13 and 128.93 at 10.11, fit a drop from 131 at one
/// gravity, INFERRED) and the deck at 107 under it.
async fn arrived(
    shared: &Arc<Shared>,
    (account, id): (AccountId, u32),
    level: u8,
    world: &Instance,
) {
    let name = &world.world.name;
    assert!(name.starts_with(&format!("drowned-{level}")), "{name}");
    assert_eq!(world.world.kind, WorldKind::Adventure);
    let at = position(shared, id).await;
    let session = SessionId((1 << 48) + u64::from(id));
    let under = move |_: &mut Store, host: &mut WorldHost| {
        let below = [at[0], at[1] - 2.0, at[2]];
        [
            deck_under(host, session, at),
            deck_under(host, session, below),
        ]
    };
    let [beam, deck] = on(shared, account, under).await;
    let on_beam = (at[1] - 131.0).abs() < 0.1 && beam == Some(130);
    assert!(on_beam, "{name}: {beam:?} under {at:?}");
    assert_eq!(deck, Some(107), "{name}: the deck under {at:?}");
}

/// The run (module docs).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_puppet_plays_the_drowned_world_from_the_atlas_to_home() {
    let Some(real) = real() else {
        return eprintln!("TRV_INSTALL, TRV_DUNGEONS or TRV_DUNGEON_ARCHIVE is not set: skipped");
    };
    let dir = tempfile::tempdir().unwrap();
    let server = server(dir.path(), &real).await;
    let shared = Arc::clone(&server.shared);
    let (alice, id, session) = puppet(&shared, "test-glyph-alice").await;
    // Bob stays in the hub, so that it thinks every tick.
    let (bob, ..) = puppet(&shared, "test-glyph-bob").await;
    let hub = world_of(&shared, bob);
    let drowned = WorldKey::of(DROWNED).unwrap();
    let level = |n| ZoneLevel::new(n).unwrap();

    // 1. The atlas's level-6 item (OBSERVED id -19): made on its own thread, the hub thinking on.
    let to = atlas_destination(&[RawField::int(0, -19)], &shared.adventure2);
    assert_eq!(to, Some(Destination::Adventure2(drowned, level(6))));
    let (world, took, thought) = trip(&shared, (alice, id), to.unwrap(), &hub).await;
    eprintln!("level 6 made and entered in {took:?}; the hub thought {thought} times meanwhile");
    arrived(&shared, (alice, id), 6, &world).await;
    let tick = libretrv_world::mobs::TICK.as_secs_f64();
    assert!(
        thought as f64 >= took.as_secs_f64() / tick / 4.0,
        "the hub thought {thought} times in {took:?}"
    );

    // 2. A walk along the deck, then the nearest lair's quest to its end.
    let [x, y, z] = position(&shared, id).await;
    let goto = PuppetAction::Goto { x: x + 3.0, y, z };
    shared.puppets.act(id, goto).await.unwrap();
    let walked = async || {
        let [nx, _, nz] = position(&shared, id).await;
        (nx - x).hypot(nz - z) >= 2.0
    };
    let first = thinks(&world).await;
    while !walked().await {
        assert!(thinks(&world).await - first < PATIENCE, "the walk");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let lairs = on(&shared, alice, move |_, host| {
        dungeons_about(host, session, KitClass::Lair, Spot::Quest)
    });
    // The nearest lair whose row runs kill quests alone: an assault waits for its trigger and a
    // swarm for its totem, which a puppet does not touch (the world's seed is random).
    let book = drowned
        .file()
        .kits
        .as_ref()
        .expect("the Drowned World's kits");
    let kills = |name: &str| {
        book.rows.get(name).is_some_and(|row| {
            !row.quests.is_empty()
                && row
                    .quests
                    .keys()
                    .all(|quest| quest.starts_with("quest_kill_"))
        })
    };
    let lair = lairs
        .await
        .into_iter()
        .find(|lair| kills(&lair.kit.name))
        .expect("a lair of kill quests near the start");
    let quest = lair
        .spots()
        .into_iter()
        .find(|(s, _)| *s == Spot::Quest)
        .unwrap()
        .1;
    let stars = move |host: &mut WorldHost| host.star_bar_shown(session).map(|bar| bar.stars);
    let before = on(&shared, alice, move |_, host| stars(host)).await;
    teleport(&shared, id, beside(quest)).await;
    let origin = lair.origin;
    let cleared = move |host: &mut WorldHost| {
        let world = host.registry.world_of(session);
        let instance = world.and_then(|world| host.registry.instance(world));
        if instance.is_some_and(|instance| instance.dungeon_cleared(origin)) {
            return true;
        }
        let killed = host.kill_mobs(alice, 48.0, false);
        let _ = killed.map(|(_, killed)| killed.len());
        false
    };
    until(&shared, alice, "the lair's quest ended", cleared).await;
    let paid = move |host: &mut WorldHost| stars(host) > before;
    until(&shared, alice, "the lair's stars", paid).await;
    let after = on(&shared, alice, move |_, host| stars(host)).await;
    eprintln!("{}: stars {before:?} -> {after:?}", lair.kit.name);

    // 3. A Large's teleporter, which stands once a player comes near, to its partner.
    let larges = on(&shared, alice, move |_, host| {
        dungeons_about(host, session, KitClass::Large, Spot::Teleporter)
    });
    let large = larges
        .await
        .into_iter()
        .next()
        .expect("a Large with a teleporter");
    let spot = (large.spots().into_iter())
        .find(|(s, _)| *s == Spot::Teleporter)
        .unwrap()
        .1;
    teleport(&shared, id, libretrv_world::dungeon_runs::stand(spot)).await;
    let near = move |host: &mut WorldHost| host.registry.portal_trip(session, None).is_some();
    until(&shared, alice, "the teleporter", near).await;
    let to = on(&shared, alice, move |_, host| {
        let to = host.registry.portal_trip(session, None).map(|(to, _)| to);
        host.loot(session, 0, Instant::now());
        to
    });
    let to = to.await.unwrap();
    let through = move |host: &mut WorldHost| {
        let world = host.registry.world_of(session);
        let instance = world.and_then(|world| host.registry.instance(world));
        let player = instance.and_then(|instance| instance.player(session));
        player.is_some_and(|player| {
            (player.position.x - to[0]).hypot(player.position.z - to[2]) < 2.0
        })
    };
    until(&shared, alice, "through the teleporter", through).await;

    // 4. The level-12 rank portal's trip, as its use asks for it; then each other level's.
    let rank = |n: u8| {
        let path = format!("placeable/portal/adventure2_flood_rank{n}_interactive");
        let content = world.host.clone();
        async move {
            let to = content.call_world(move |_, host| {
                let book = &host.registry.content().portals;
                book.get(&path)
                    .map(|portal| portal_destination(portal, false, &host.adventure2))
            });
            to.await.unwrap()
        }
    };
    let to = rank(12).await.expect("the install's rank-12 portal");
    assert_eq!(to, Some(Destination::Adventure2(drowned, level(12))));
    let (world, took, thought) = trip(&shared, (alice, id), to.unwrap(), &hub).await;
    eprintln!("level 12 made and entered in {took:?}; the hub thought {thought} times meanwhile");
    arrived(&shared, (alice, id), 12, &world).await;
    for n in [7, 8, 9, 10, 11, 13, 14, 15] {
        let to = match rank(n).await {
            Some(to) => to.unwrap(),
            None => atlas_destination(
                &[RawField::int(0, -19 - (i64::from(n) - 6))],
                &shared.adventure2,
            )
            .unwrap(),
        };
        assert_eq!(to, Destination::Adventure2(drowned, level(n)));
        let (world, took, thought) = trip(&shared, (alice, id), to, &hub).await;
        eprintln!(
            "level {n} made and entered in {took:?}; the hub thought {thought} times meanwhile"
        );
        arrived(&shared, (alice, id), n, &world).await;
    }

    // 5. Home.
    move_puppet(&shared, id, alice, Destination::Hub).await;
    assert_eq!(world_of(&shared, alice).world.kind, WorldKind::Hub);
    server.shutdown().await;
}
