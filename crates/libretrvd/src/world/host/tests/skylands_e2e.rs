//! The Cursed Skylands end to end (notes/sky/plan.md U13, gems G40), as
//! [`super::drowned_e2e`] plays the Drowned World: a puppet in a running trvd on the install's
//! content, `world.dungeons` and `world.dungeon_archive` as startup loads them, the Skylands
//! served by `world.skylands`'s default, its store on disk so that each world runs on a thread of
//! its own.
//!
//! 1. From the hub, the atlas's level-8 item's trip (OBSERVED id -29): the world made on that
//!    visit, on its own thread while the hub keeps thinking, the puppet arriving one over its
//!    start's islands pad's beam (the beam cell + 1, OBSERVED; the beam is no floor to it) over the
//!    pad's floor.
//! 2. It walks, then goes to the nearest lair whose quest is a kill quest (an assault waits for
//!    its trigger and a swarm for its totem, which a puppet does not touch; the world's seed is
//!    random), which wakes with its crew, its controller's boss and its residents (the kit's plan,
//!    `libretrv_world::dungeon_runs::KitPlan`); they die by its hand (an admin's kill, each as its
//!    hit would kill it) until the lair's quest ends: the lair cleared and its stars paid.
//! 3. Home.
//!
//! Install-gated: `TRV_INSTALL=<a 103-475 install> TRV_DUNGEONS=<the dungeons folder>
//! TRV_DUNGEON_ARCHIVE=<the archive's poi folder> cargo test -p libretrvd --lib skylands_e2e`;
//! without them it prints that it skipped.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use libretrv_admin::PuppetAction;
use libretrv_codec::RawField;
use libretrv_frame::FramingKeys;
use libretrv_store::{AccountId, Actor, Store, WorldKind};
use libretrv_world::SessionId;
use libretrv_world::dungeon_runs::KitPlan;
use libretrv_world::dungeons::{KitClass, PlacedDungeon, Spot};
use libretrv_world::worlds::{WorldKey, ZoneLevel, adventure2::SKYLANDS};

use super::super::WorldHost;
use crate::RunningServer;
use crate::config::Config;
use crate::server::Shared;
use crate::travel::{Destination, atlas_destination, move_puppet};
use crate::world::Instance;
use crate::world::puppets::PuppetSpec;

/// The most of a world's thinks a wait lasts: a minute of an idle machine's, one every 40 ms.
const PATIENCE: u64 = 1_500;

/// The beam's block kind (FACT, `placeable/deco/tutorial_tower_beam`).
const BEAM: u16 = 59;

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
    let config = Config::parse(&text, "skylands.yaml").unwrap();
    assert!(config.world.skylands, "the Cursed Skylands on by default");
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
        .skylands(config.world.skylands)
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

/// Where puppet `id` stands.
async fn position(shared: &Shared, id: u32) -> [f32; 3] {
    shared.puppets.report(id).await.unwrap().position
}

/// The ground of `session`'s world.
fn ground_of(host: &WorldHost, session: SessionId) -> Option<Arc<libretrv_world::AdventureGround>> {
    let world = host.registry.world_of(session)?;
    host.registry.instance(world)?.adventure_ground()
}

/// The beam and the floor under `at` in `session`'s world: the start pad's beam cell whose
/// column `at` stands in, and the highest block under it.
fn pad_under(host: &WorldHost, session: SessionId, [x, _, z]: [f32; 3]) -> Option<[i32; 2]> {
    let ground = ground_of(host, session)?;
    let [x, z] = [x, z].map(|v| v.floor() as i32);
    let hex = ground.layout().column_hex(x, z);
    let pad = ground.shrines().iter().find(|shrine| shrine.hex == hex)?;
    let beam = pad.dungeon.origin[1] + pad.beam;
    let floor = (0..beam).rev().find(|&y| ground.solid(x, y, z))?;
    (ground.cell(x, beam, z).kind == BEAM).then_some([beam, floor])
}

/// The lairs about `session`'s player's hex (three rings) whose crew's controller runs a kill
/// quest, nearest first, each with its plan.
fn kill_lairs(host: &WorldHost, session: SessionId) -> Vec<(Arc<PlacedDungeon>, KitPlan)> {
    let Some(ground) = ground_of(host, session) else {
        return Vec::new();
    };
    let world = host.registry.world_of(session);
    let instance = world.and_then(|world| host.registry.instance(world));
    let Some(at) = instance
        .and_then(|instance| instance.player(session))
        .map(|p| p.position)
    else {
        return Vec::new();
    };
    let hex = ground.layout().cell_at(at.x, at.z);
    let lairs = (0..=3)
        .flat_map(|ring| hex.ring(ring))
        .flat_map(|hex| ground.dungeons_of(hex).to_vec())
        .filter(|d| d.class == KitClass::Lair && d.spots().iter().any(|(s, _)| *s == Spot::Quest));
    let mut found: Vec<(Arc<PlacedDungeon>, KitPlan)> = lairs
        .filter_map(|lair| {
            let [x, _, z] = lair.origin;
            let biome = ground.recipe().zones[ground.zone_at(x, z)?].biome;
            let plan = KitPlan::of_ground(&ground, &lair, biome)?;
            let quest = plan.boss.as_ref()?.quest.as_deref()?;
            quest.starts_with("quest_kill_").then_some((lair, plan))
        })
        .collect();
    let away = |d: &Arc<PlacedDungeon>| {
        let [x, _, z] = d.origin;
        (x as f32 - at.x).hypot(z as f32 - at.z)
    };
    found.sort_by(|a, b| away(&a.0).total_cmp(&away(&b.0)));
    found
}

/// The run (module docs).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_puppet_plays_the_cursed_skylands_from_the_atlas_to_home() {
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
    let skylands = WorldKey::of(SKYLANDS).unwrap();
    let level = ZoneLevel::new(8).unwrap();

    // 1. The atlas's level-8 item: made on its own thread, the hub thinking on.
    let to = atlas_destination(&[RawField::int(0, -29)], &shared.adventure2);
    assert_eq!(to, Some(Destination::Adventure2(skylands, level)));
    let before = thinks(&hub).await;
    let began = Instant::now();
    move_puppet(&shared, id, alice, to.unwrap()).await;
    let took = began.elapsed();
    let thought = thinks(&hub).await - before;
    eprintln!("level 8 made and entered in {took:?}; the hub thought {thought} times meanwhile");
    let world = world_of(&shared, alice);
    let name = world.world.name.clone();
    assert!(name.starts_with("skylands-8"), "{name}");
    assert_eq!(world.world.kind, WorldKind::Adventure);
    let tick = libretrv_world::mobs::TICK.as_secs_f64();
    assert!(
        thought as f64 >= took.as_secs_f64() / tick / 4.0,
        "the hub thought {thought} times in {took:?}"
    );
    let at = position(&shared, id).await;
    let pad = on(&shared, alice, move |_, host| pad_under(host, session, at)).await;
    let [beam, floor] = pad.unwrap_or_else(|| panic!("{name}: no start pad's beam under {at:?}"));
    assert!(
        (at[1] - (beam + 1) as f32).abs() < 0.1,
        "{name}: {at:?} over the beam at {beam}"
    );
    eprintln!("arrived at {at:?}, one over the beam at {beam}, the pad's floor at {floor}");

    // 2. A walk, then the nearest kill-quest lair's quest to its end, its crew killed.
    let [x, y, z] = at;
    let goto = PuppetAction::Goto { x: x + 3.0, y, z };
    shared.puppets.act(id, goto).await.unwrap();
    let first = thinks(&world).await;
    loop {
        let [nx, _, nz] = position(&shared, id).await;
        if (nx - x).hypot(nz - z) >= 2.0 {
            break;
        }
        assert!(thinks(&world).await - first < PATIENCE, "the walk");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let lairs = on(&shared, alice, move |_, host| kill_lairs(host, session)).await;
    let (lair, plan) = lairs
        .into_iter()
        .next()
        .expect("a kill-quest lair near the start");
    let quest = (lair.spots().into_iter())
        .find(|(s, _)| *s == Spot::Quest)
        .unwrap()
        .1;
    let stars = move |host: &mut WorldHost| host.star_bar_shown(session).map(|bar| bar.stars);
    let before = on(&shared, alice, move |_, host| stars(host)).await;
    let began = Instant::now();
    let [qx, qy, qz] = quest;
    let beside = [qx as f32 + 1.5, qy as f32, qz as f32 + 0.5];
    let action = PuppetAction::Teleport {
        x: beside[0],
        y: beside[1],
        z: beside[2],
    };
    shared.puppets.act(id, action).await.unwrap();
    let killed = Arc::new(AtomicUsize::new(0));
    let (origin, count) = (lair.origin, Arc::clone(&killed));
    let cleared = move |host: &mut WorldHost| {
        let world = host.registry.world_of(session);
        let instance = world.and_then(|world| host.registry.instance(world));
        if instance.is_some_and(|instance| instance.dungeon_cleared(origin)) {
            return true;
        }
        if let Ok((_, mobs)) = host.kill_mobs(alice, 48.0, false) {
            count.fetch_add(mobs.len(), Ordering::Relaxed);
        }
        false
    };
    until(&shared, alice, "the lair's quest ended", cleared).await;
    let paid = move |host: &mut WorldHost| stars(host) > before;
    until(&shared, alice, "the lair's stars", paid).await;
    let after = on(&shared, alice, move |_, host| stars(host)).await;
    let killed = killed.load(Ordering::Relaxed);
    let quest = plan.boss.as_ref().and_then(|boss| boss.quest.clone());
    eprintln!(
        "{} at {origin:?} ({quest:?}, {} residents): {killed} killed, cleared in {:?}, stars {before:?} -> {after:?}",
        lair.kit.name,
        plan.residents.len(),
        began.elapsed()
    );
    // Its crew stood: the controller's boss and every resident died by the puppet's hand.
    assert!(killed > plan.residents.len(), "{killed} killed");

    // 3. Home.
    move_puppet(&shared, id, alice, Destination::Hub).await;
    assert_eq!(world_of(&shared, alice).world.kind, WorldKind::Hub);
    server.shutdown().await;
}
