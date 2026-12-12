//! The Delves end to end (plan D10, outcome 4): puppets in a running trvd on the install's
//! content, every step through the code a client's message reaches.
//!
//! 1. A private run: a puppet places a t2 Depth Stepper in its lot, readies and rushes 23, goes
//!    in, walks each tier's chain (a teleport room to room, admin kills clearing them, its
//!    monoliths woken), meets X and the crowd, Loots the skulls, kills the boss, breaks the
//!    chest, finds the start room's and the lair's deltaliths and the lair's props served as the
//!    host's stations, uses the station and the portal, reaches tier 2's vault, opens it with a
//!    Delve Shadowkey, is counted in its metrics and goes home.
//! 2. A public launch: two puppets on the sign launch into one public delve; one dies (an
//!    admin's kill) in an uncleared room and comes back at the cleared one.
//!
//! Install-gated: `TRV_INSTALL=<a 103-457 install> TRV_PRIVATE_ENTRY=<a captured hub's shared
//! entry> cargo test -p libretrvd --lib delves_e2e` (the hub's ground and lots are the entry's);
//! without them they print that they skipped.
//!
//! The worlds run on their own clock, so every step waits on what the world did, never on the
//! wall clock: a request goes once the one before it was answered, mobs die in the job that finds
//! them born (a puppet left among them dies on a loaded machine, and its respawn takes it off its
//! step), and a wait fails only after [`PATIENCE`] of the host's thinks.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_admin::PuppetAction;
use libretrv_frame::FramingKeys;
use libretrv_store::{AccountId, Actor, Store, WorldId, WorldKind};
use libretrv_world::delves::devices::{DeviceKind, DeviceState};
use libretrv_world::delves::events::Part;
use libretrv_world::delves::rating::Pair;
use libretrv_world::delves::station::{self, StationPart};
use libretrv_world::delves::store::DelveRecord;
use libretrv_world::delves::{lair, path};
use libretrv_world::{ColumnTerrain, DelveKind, EntityId, ItemStack, SessionId};

use super::super::{BuildRequest, WorldHost};
use crate::RunningServer;
use crate::delves::Ask;
use crate::protocol::delves::gateway::GatewayFields;
use crate::server::Shared;
use crate::store_actor::WorldHandle;
use crate::travel::Destination;
use crate::world::Instance;
use crate::world::net_event::{self, Param};
use crate::world::puppets::PuppetSpec;

const STEPPER: &str = "placeable/matchmaker/t2/private";
const KEY: &str = "item/key/delvekey_01";
const SIGN: u64 = 900_201;
/// Run 2's private pair (gap-2-2): depths 23 to 126.
const RATED: Pair = Pair::new(5880.5615, 5955.0957);
/// The most of the host's thinks a wait lasts: a minute of an idle machine's, one every 40 ms. A
/// loaded machine thinks less often, so a wait stretches with the worlds it waits on.
const PATIENCE: u64 = 1_500;

/// The install and the captured hub's entry, or `None` (the run skipped) without them.
fn install() -> Option<(PathBuf, PathBuf)> {
    let root = PathBuf::from(std::env::var_os("TRV_INSTALL")?);
    let entry = PathBuf::from(std::env::var_os("TRV_PRIVATE_ENTRY")?);
    (root.join("manifest.txt").is_file() && entry.is_file()).then_some((root, entry))
}

/// A running trvd on the install's content with `world.delves`, its hub the captured `entry`'s
/// with the Public Delve Queue's sign, players' deaths on; `accounts` allowed.
async fn server(
    (root, entry_path): &(PathBuf, PathBuf),
    accounts: &[&str],
) -> (RunningServer, Vec<AccountId>) {
    use crate::world::content::{BaseStats, CapturedEntryContent, PlayerBuilder};
    let mut store = Store::open_in_memory().unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let accounts: Vec<AccountId> = (accounts.iter())
        .map(|glyph| store.accounts().allow(admin, glyph, None).unwrap().id)
        .collect();
    let content = crate::world::tables::from_install(root).unwrap();
    let sign = {
        use libretrv_codec::Message as _;
        let at = [20.5, 85.0, 20.5];
        let transform = crate::protocol::transform_component(at, None, Some(0.0));
        let prefab = "placeable/matchmaker_delve_public_interactive";
        let message = crate::protocol::object_spawn(SIGN, prefab, transform, at);
        libretrv_codec::generated::exe_103_457::WorldSpawnEntity::from_raw(&message).unwrap()
    };
    let install = libretrv_content::Install::open(root).unwrap();
    let data = libretrv_world::data::Data::builtin();
    let players = PlayerBuilder::load(&install, BaseStats::of(data)).unwrap();
    let file = CapturedEntryContent::load(entry_path).unwrap();
    let entry = crate::HubEntry::new(&file, Arc::new(players), Some(0)).unwrap();
    let entry = entry.with_spawn(sign);
    // Its lots past the entry's come with the captured columns beside it (`world.map_columns`,
    // `<capture>.map-columns.jsonl` beside `<capture>[.built].world-shared.jsonl`).
    let name = (entry_path.to_string_lossy())
        .replace(".built.world-shared.", ".world-shared.")
        .replace(".world-shared.", ".map-columns.");
    let columns = crate::world::columns::CapturedColumns::load(std::path::Path::new(&name));
    let mut builder = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
        .store(store)
        .hub_entry(Arc::new(entry))
        .world_content(content)
        .player_death(true);
    if let Ok(columns) = columns {
        let stream = crate::MapStreamSettings { radius: 96 };
        builder = builder.map_columns(Arc::new(columns)).map_stream(stream);
    }
    builder.delves = true;
    builder.gateway_kinds = Arc::new(crate::delves::private::GatewayKinds::from_install(root));
    (builder.start().await.unwrap(), accounts)
}

/// A puppet of `account` in the hub: its id and session.
async fn puppet(shared: &Arc<Shared>, account: AccountId) -> (u32, SessionId) {
    let spec = PuppetSpec {
        account,
        world: None,
        name: None,
        visible: true,
    };
    let status = shared.puppets.add(shared, spec).await.unwrap();
    (status.id, session_of(status.id))
}

/// Puppet `id`'s session (`crate::world::puppets`).
fn session_of(id: u32) -> SessionId {
    SessionId((1 << 48) + u64::from(id))
}

/// The world `account` plays in.
fn world_of(shared: &Shared, account: AccountId) -> Option<Arc<Instance>> {
    let (_, at) = shared.worlds.of_account(account)?;
    shared.worlds.get(at.world.id)
}

/// `f` on the host of `account`'s world.
async fn on<T: Send + 'static>(
    shared: &Shared,
    account: AccountId,
    f: impl FnOnce(&mut Store, &mut WorldHost) -> T + Send + 'static,
) -> T {
    let instance = world_of(shared, account).expect("in a world");
    instance.host.call_world(f).await.unwrap()
}

/// The host's thinks so far: the worlds' clock. The test's trvd keeps its store in memory, so
/// every world runs on its store thread, in one host.
async fn thinks(shared: &Shared) -> u64 {
    let host = WorldHandle::from(shared.store.clone());
    let count = host.call_world(|_, host| host.think_phases().worlds.count);
    count.await.unwrap()
}

/// Waits until `done` holds, at most [`PATIENCE`] thinks.
async fn wait(shared: &Shared, what: &str, mut done: impl AsyncFnMut() -> bool) {
    let first = thinks(shared).await;
    while !done().await {
        let spent = thinks(shared).await - first;
        assert!(spent < PATIENCE, "waited {spent} thinks for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Waits until `done` holds for `account`'s world host ([`wait`]).
async fn until(
    shared: &Shared,
    account: AccountId,
    what: &str,
    done: impl Fn(&mut WorldHost) -> bool + Clone + Send + 'static,
) {
    let held = async || {
        let Some(instance) = world_of(shared, account) else {
            return false;
        };
        let done = done.clone();
        (instance.host.call_world(move |_, host| done(host)).await).unwrap_or(false)
    };
    wait(shared, what, held).await;
}

/// Puppet `id` stands at `at`.
async fn teleport(shared: &Shared, id: u32, at: [f32; 3]) {
    let [x, y, z] = at;
    let action = PuppetAction::Teleport { x, y, z };
    shared.puppets.act(id, action).await.unwrap();
}

/// A block's box, both corners inside.
type Bounds = ([i32; 3], [i32; 3]);

/// Tier `n`'s ground in the delve `world`.
struct Ground {
    /// Its room points.
    rooms: Vec<[f32; 3]>,
    /// Its lair's P.
    p: [f32; 3],
    /// Its start's box and its lair's.
    start: Bounds,
    lair: Bounds,
}

/// Tier `n`'s ground in the delve `world`; `None` outside a delve or past the ground.
fn ground(host: &WorldHost, world: WorldId, n: u32) -> Option<Ground> {
    let instance = host.registry.instance(world)?;
    let set = instance.column_terrain().and_then(ColumnTerrain::set)?;
    let index = set.beyond().delve()?.index(n)?;
    let rooms = (index.blocks.iter())
        .map(|block| block.room_point.map(|v| v as f32 + 0.5))
        .collect();
    let p = index.lair.p.map(|v| v as f32);
    Some(Ground {
        rooms,
        p: [p[0] + 0.5, p[1], p[2] + 0.5],
        start: index.start.block.bounds,
        lair: index.lair.block.bounds,
    })
}

/// Tier `n`'s deltaliths standing in `bounds`: its start's or its lair's, whichever streams in
/// first.
fn signs_in(host: &WorldHost, world: WorldId, n: u32, (low, high): Bounds) -> usize {
    let inside =
        |at: [f32; 3]| (0..3).all(|k| (low[k]..=high[k]).contains(&(at[k].floor() as i32)));
    let signs = devices(host, world, n, DeviceKind::Deltalith);
    signs.into_iter().filter(|&(_, at)| inside(at)).count()
}

/// The devices of `kind` of tier `n` standing in `world`, and where.
fn devices(
    host: &WorldHost,
    world: WorldId,
    n: u32,
    kind: DeviceKind,
) -> Vec<(EntityId, [f32; 3])> {
    let Some(instance) = host.registry.instance(world) else {
        return Vec::new();
    };
    (instance.devices())
        .filter(|(_, device)| device.kind == kind && device.tier == n)
        .filter_map(|(id, _)| Some((id, instance.delve_device(id)?.1)))
        .collect()
}

/// The device of `kind` of tier `n`, once one stands.
async fn device(
    shared: &Shared,
    account: AccountId,
    n: u32,
    kind: DeviceKind,
) -> (EntityId, [f32; 3]) {
    let world = world_of(shared, account).unwrap().world.id;
    let found = move |host: &mut WorldHost| !devices(host, world, n, kind).is_empty();
    until(shared, account, &format!("{kind:?}"), found).await;
    on(shared, account, move |_, host| {
        devices(host, world, n, kind)[0]
    })
    .await
}

/// `session`'s Loot or interaction on `subject`.
async fn interact(shared: &Shared, account: AccountId, session: SessionId, subject: EntityId) {
    let id = i64::try_from(subject.0).unwrap();
    on(shared, account, move |store, host| {
        host.world_interaction(store, session, id, 1);
    })
    .await;
}

/// Beside `at`, on its floor.
fn beside(at: [f32; 3]) -> [f32; 3] {
    [at[0] + 1.5, at[1], at[2] + 0.5]
}

/// Tier `n` of the delve `account`'s puppet `id` is in, from its start to its boss's death: its
/// start room's deltaliths; each room visited and cleared, its monoliths woken, until X is met;
/// the crowd at the skull pile, the lair's deltaliths; the skulls Looted; the boss killed.
async fn clear_tier(shared: &Shared, account: AccountId, id: u32, n: u32) {
    let session = session_of(id);
    let world = world_of(shared, account).unwrap().world.id;
    let tier = on(shared, account, move |_, host| ground(host, world, n))
        .await
        .expect("the tier's ground");
    let met = move |_: &mut Store, host: &mut WorldHost| {
        let instance = host.registry.instance(world);
        instance.is_some_and(|instance| path::objective_met(instance, n))
    };
    let start = tier.start;
    let signs = move |host: &mut WorldHost| signs_in(host, world, n, start) > 0;
    until(shared, account, "the start room's deltaliths", signs).await;
    let kill = move |_: &mut Store, host: &mut WorldHost| host.kill_mobs(account, 64.0, false);
    // Each pass: every room visited, its mobs killed; then every monolith woken and its pack
    // killed in the job that finds it born.
    let pass = async || {
        let monoliths = on(shared, account, move |_, host| {
            devices(host, world, n, DeviceKind::Monolith)
        })
        .await;
        let rooms = tier.rooms.iter().map(|&room| (room, None));
        let monoliths = (monoliths.into_iter()).map(|(monolith, at)| (beside(at), Some(monolith)));
        for (at, monolith) in rooms.chain(monoliths) {
            teleport(shared, id, at).await;
            match monolith {
                None => {
                    on(shared, account, kill).await.unwrap();
                }
                Some(monolith) => {
                    interact(shared, account, session, monolith).await;
                    let killed = move |host: &mut WorldHost| {
                        woken(host, world, monolith) && host.kill_mobs(account, 64.0, false).is_ok()
                    };
                    until(shared, account, "a monolith's pack", killed).await;
                }
            }
            if on(shared, account, met).await {
                return true;
            }
        }
        false
    };
    wait(shared, &format!("tier {n}'s X"), pass).await;
    // The crowd at the skull pile, then trigger #2's Loot.
    teleport(shared, id, beside(tier.p)).await;
    let second = device(shared, account, n, DeviceKind::Trigger2).await.0;
    let lair = tier.lair;
    let signs = move |host: &mut WorldHost| signs_in(host, world, n, lair) > 0;
    until(shared, account, "the lair's deltaliths", signs).await;
    interact(shared, account, session, second).await;
    let killed = move |host: &mut WorldHost| {
        let instance = host.registry.instance(world);
        let Some(boss) = instance.and_then(|instance| lair::boss_of(instance, n)) else {
            return false;
        };
        let killed = host.kill_mobs(account, 48.0, false);
        killed.is_ok_and(|(_, killed)| killed.iter().any(|mob| mob.entity == boss))
    };
    until(shared, account, "the boss killed", killed).await;
}

/// Whether the monolith `monolith` of `world` woke: its pack born.
fn woken(host: &WorldHost, world: WorldId, monolith: EntityId) -> bool {
    let instance = host.registry.instance(world);
    let device = instance.and_then(|instance| instance.delve_device(monolith));
    device.is_some_and(
        |(device, _)| matches!(&device.state, DeviceState::Monolith(state) if state.done),
    )
}

/// The tier-`n` chest broken by `id`'s swings, from in front of it: again whenever the puppet
/// stopped swinging first (its 30 s ran out, or it was knocked off).
async fn break_chest(shared: &Shared, account: AccountId, id: u32, n: u32, heavy: bool) {
    let world = world_of(shared, account).unwrap().world.id;
    let (chest, at) = device(shared, account, n, DeviceKind::Chest { heavy }).await;
    let gone = move |_: &mut Store, host: &mut WorldHost| {
        let instance = host.registry.instance(world);
        instance.is_some_and(|instance| instance.delve_device(chest).is_none())
    };
    let swung = async || {
        if on(shared, account, gone).await {
            return true;
        }
        let mode = shared.puppets.report(id).await.unwrap().mode;
        if !matches!(mode.as_str(), "attacking" | "dead") {
            teleport(shared, id, [at[0], at[1], at[2] - 1.5]).await;
            let face = PuppetAction::Face { yaw_degrees: 0.0 };
            shared.puppets.act(id, face).await.unwrap();
            let attack = PuppetAction::Attack { seconds: 30.0 };
            shared.puppets.act(id, attack).await.unwrap();
        }
        false
    };
    wait(shared, "the chest broken", swung).await;
    shared.puppets.act(id, PuppetAction::Stop).await.unwrap();
}

/// Tier `n`'s lair props answer as the host's own stations do: the armor forge's store, the
/// deconstructor's window; in a vault tier the shadowkey station's too and the storage chest
/// as the player's own storage.
async fn lair_stations(
    shared: &Shared,
    account: AccountId,
    session: SessionId,
    n: u32,
    vault: bool,
) {
    let mut props = vec![DeviceKind::Armorforge, DeviceKind::Deconstructor];
    if vault {
        props.extend([DeviceKind::ShadowkeyStation, DeviceKind::PersonalChest]);
    }
    for kind in props {
        let (prop, _) = device(shared, account, n, kind).await;
        let served = on(shared, account, move |_, host| {
            let subject = i64::try_from(prop.0).unwrap();
            let content = Arc::clone(host.registry.content());
            match kind {
                DeviceKind::Armorforge => host.merchant_at(session, subject).is_some(),
                DeviceKind::PersonalChest => (host.hosted_device(session, subject))
                    .is_some_and(|(path, _)| super::super::is_chest(&content, &path)),
                _ => (host.station_at(session, subject))
                    .is_some_and(|(_, station)| super::super::crafting::serves(&station, &content)),
            }
        });
        assert!(served.await, "tier {n}'s {kind:?} not served");
    }
}

/// The station of tier `n` used once ready, its summoning done, and `id` through the portal into
/// tier `n + 1`.
async fn next_tier(shared: &Shared, account: AccountId, id: u32, n: u32) {
    let session = session_of(id);
    let world = world_of(shared, account).unwrap().world.id;
    let (station, at) = device(shared, account, n, DeviceKind::Station).await;
    teleport(shared, id, beside(at)).await;
    // A use counts once a tick made it ready, its destination the next tier's record's.
    let ready = move |host: &mut WorldHost| {
        let instance = host.registry.instance(world);
        let parts = instance.map(|instance| station::view_parts(instance, station));
        parts.unwrap_or_default().iter().any(|part| {
            matches!(part, Part::Station(StationPart::Station(view)) if view.destination.is_some())
        })
    };
    until(shared, account, "the station ready", ready).await;
    interact(shared, account, session, station).await;
    let (portal, _) = device(shared, account, n, DeviceKind::Portal).await;
    interact(shared, account, session, portal).await;
    let x0 = 832.0 * (n + 1) as f32;
    let arrived = move |host: &mut WorldHost| {
        let player = (host.registry.instance(world)).and_then(|instance| instance.player(session));
        player.is_some_and(|player| player.position.x >= x0 && player.position.x < x0 + 832.0)
    };
    until(shared, account, "the next tier", arrived).await;
}

/// The metric `name`'s value of `account`'s player.
fn metric(host: &WorldHost, account: AccountId, name: &'static str) -> i64 {
    let index = libretrv_content::tables::player_metric(name).unwrap() as usize;
    let tally = host.session_of_account(account).and_then(|session| {
        let tally = host.members.get(&session)?.tally.as_ref()?;
        Some(tally.values()[index])
    });
    tally.unwrap_or(0)
}

/// The private run (module docs).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_puppet_runs_its_private_delve_from_the_stepper_to_the_vault_and_home() {
    let Some(root) = install() else {
        return eprintln!("TRV_INSTALL or TRV_PRIVATE_ENTRY is not set: skipped");
    };
    let (server, accounts) = server(&root, &["test-glyph-a"]).await;
    let shared = Arc::clone(&server.shared);
    let alice = accounts[0];
    let (id, session) = puppet(&shared, alice).await;

    // Rated for 23 and up, holding a stepper and a key; its lot claimed.
    on(&shared, alice, move |store, host| {
        let mut record = DelveRecord::load(store, alice).unwrap();
        record.set_pair(DelveKind::Private, -1, RATED);
        record.save(store, alice).unwrap();
        let held = [ItemStack::new(STEPPER, 1), ItemStack::new(KEY, 1)];
        (host.grant_items(store, Actor::server(), "test", alice, &held, "test")).unwrap();
    })
    .await;
    let plot = on(&shared, alice, move |_, host| {
        let hub = host.registry.world_of(session)?;
        let instance = host.registry.instance(hub)?;
        let free = instance.plots().find(|plot| plot.owner.is_none())?;
        Some((free.id, free.spec))
    })
    .await
    .expect("a free lot");
    teleport(&shared, id, plot.1.stand()).await;
    on(&shared, alice, move |store, host| {
        host.claim_plot(store, session, plot.0).unwrap();
    })
    .await;
    let ready = move |host: &mut WorldHost| {
        let hub = host.registry.world_of(session);
        let instance = hub.and_then(|hub| host.registry.instance(hub));
        let mut plots = instance.into_iter().flat_map(|instance| instance.plots());
        plots.any(|view| view.id == plot.0 && view.state == libretrv_world::PlotState::Ready)
    };
    until(&shared, alice, "the cornerstone ready", ready).await;

    // The stepper on the lot's floor, Ready and Rush at 23: the puppet goes in.
    let floor = plot.1.floor;
    let cell = on(&shared, alice, move |_, host| {
        let hub = host.registry.world_of(session)?;
        let instance = host.registry.instance(hub)?;
        let band = instance.cornerstone(alice)?.band;
        let air = |x, y, z| {
            instance.block_at(libretrv_world::BlockPos { x, y, z }) == libretrv_world::Block::Air
        };
        let [x0, _, z0] = band.min();
        let [x1, _, z1] = band.max();
        let cells = (x0 + 2..x1 - 1).flat_map(|x| (z0 + 2..z1 - 1).map(move |z| (x, z)));
        let free = cells.flat_map(|(x, z)| (floor..floor + 12).map(move |y| [x, y, z]));
        free.into_iter()
            .find(|&[x, y, z]| air(x, y, z) && air(x, y + 1, z) && !air(x, y - 1, z))
    })
    .await
    .expect("a free cell in the lot");
    teleport(
        &shared,
        id,
        [cell[0] as f32 + 0.5, cell[1] as f32, cell[2] as f32 - 2.5],
    )
    .await;
    let stepper = on(&shared, alice, move |store, host| {
        let request = BuildRequest::PlaceObject {
            pos: cell,
            item: STEPPER.as_bytes().to_vec().into(),
            orientation: 1,
        };
        host.build(store, session, request, Instant::now());
        let hub = host.registry.world_of(session).unwrap();
        let at = libretrv_world::BlockPos {
            x: cell[0],
            y: cell[1],
            z: cell[2],
        };
        let instance = host.registry.instance(hub)?;
        instance.object_at(at)?.entity
    })
    .await
    .expect("the stepper stands");
    // Each event once the one before it was answered: the depth stepped, then Ready.
    let gateway = Param::Int64(i64::try_from(stepper.0).unwrap());
    type Answered = fn(&GatewayFields) -> bool;
    let steps: [(_, &str, Answered); 2] = [
        (net_event::UPDATE_DEPTH, "the depth", |fields| {
            fields.depth == 23
        }),
        (net_event::ON_READY, "Ready", |fields| fields.ready),
    ];
    for (event, what, answer) in steps {
        let params = [gateway.clone(), Param::Int(23)];
        on(&shared, alice, move |_, host| {
            host.gateway_event(session, event, &params, Instant::now());
        })
        .await;
        let answered = move |host: &mut WorldHost| host.gateway_fields(stepper).is_some_and(answer);
        until(&shared, alice, what, answered).await;
    }
    let params = [gateway, Param::Int(23)];
    on(&shared, alice, move |_, host| {
        host.gateway_event(session, net_event::ON_RUSH, &params, Instant::now());
    })
    .await;
    let in_delve = async || {
        world_of(&shared, alice).is_some_and(|instance| instance.world.kind == WorldKind::Delve)
    };
    wait(&shared, "the delve", in_delve).await;
    let delve = world_of(&shared, alice).unwrap().world.id;

    // Tiers 0 and 1: cleared, the chest broken, through the portal.
    for n in 0..2 {
        clear_tier(&shared, alice, id, n).await;
        break_chest(&shared, alice, id, n, false).await;
        if n == 0 {
            lair_stations(&shared, alice, session, n, false).await;
        }
        next_tier(&shared, alice, id, n).await;
    }
    // Tier 2, the vault: its heavy chest, then its Shadowy Soul Vault opened with the key.
    clear_tier(&shared, alice, id, 2).await;
    break_chest(&shared, alice, id, 2, true).await;
    lair_stations(&shared, alice, session, 2, true).await;
    let (_, at) = device(&shared, alice, 2, DeviceKind::ShadowChest).await;
    teleport(&shared, id, beside(at)).await;
    // The key's use: its item the interaction's subject, as a client's is.
    let key = on(&shared, alice, move |_, host| {
        let bag = host.registry.inventory(session)?;
        let mut items = bag.items();
        items
            .find(|(_, _, slot)| slot.item.prefab == KEY)
            .map(|(_, _, slot)| slot.item.id)
    })
    .await
    .expect("the key held");
    interact(&shared, alice, session, key).await;
    let spent = move |host: &mut WorldHost| {
        let held = host
            .registry
            .inventory(session)
            .map(|bag| bag.count_of(KEY));
        held == Some(0)
    };
    until(&shared, alice, "the key used", spent).await;

    // The floors counted; then home.
    let counted = move |host: &mut WorldHost| {
        metric(host, alice, "PrivateDelvesCompleted") >= 3
            && metric(host, alice, "DeepestPrivateDelve") >= 25
    };
    until(&shared, alice, "the floors counted", counted).await;
    crate::travel::move_puppet(&shared, id, alice, Destination::Hub).await;
    let home = world_of(&shared, alice).unwrap();
    assert_eq!(home.world.kind, WorldKind::Hub);
    assert!(shared.worlds.get(delve).is_some(), "the delve lingers");
    server.shutdown().await;
}

/// The public launch, a death and the respawn (module docs).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_puppets_launch_into_one_public_delve_and_one_comes_back_at_the_cleared_room() {
    let Some(root) = install() else {
        return eprintln!("TRV_INSTALL or TRV_PRIVATE_ENTRY is not set: skipped");
    };
    let (server, accounts) = server(&root, &["test-glyph-a", "test-glyph-b"]).await;
    let shared = Arc::clone(&server.shared);
    let (alice, bob) = (accounts[0], accounts[1]);
    let (a, a_session) = puppet(&shared, alice).await;
    let (_, b_session) = puppet(&shared, bob).await;
    for (account, session) in [(alice, a_session), (bob, b_session)] {
        on(&shared, account, move |store, host| {
            host.world_interaction(store, session, SIGN as i64, 1);
        })
        .await;
    }
    let queued = |shared: &Shared| {
        [alice, bob]
            .iter()
            .all(|&account| shared.delves.queued(account).is_some())
    };
    wait(&shared, "both queued", async || queued(&shared)).await;
    let now = Instant::now() + Duration::from_secs(91);
    assert!(shared.delves.ask(Ask::PublicTick { now }));
    let delve_of = |account| {
        world_of(&shared, account)
            .filter(|instance| instance.world.kind == WorldKind::Delve)
            .map(|instance| instance.world.id)
    };
    let launched = async || delve_of(alice).is_some() && delve_of(bob).is_some();
    wait(&shared, "the launch", launched).await;
    let world = delve_of(alice).unwrap();
    assert_eq!(delve_of(bob), Some(world));
    let mode = shared.delves.mode_of(world);
    assert_eq!(mode, Some(DelveKind::Public));

    // Room 0 cleared; alice dies in room 1 and comes back at room 0.
    let rooms = on(&shared, alice, move |_, host| ground(host, world, 0))
        .await
        .unwrap()
        .rooms;
    teleport(&shared, a, rooms[0]).await;
    let cleared = move |host: &mut WorldHost| {
        let _ = host.kill_mobs(alice, 48.0, false);
        let instance = host.registry.instance(world).unwrap();
        let state = instance.delve().unwrap().service().state();
        state.scalars.rooms_cleared >= 1
    };
    until(&shared, alice, "room 0 cleared", cleared).await;
    teleport(&shared, a, rooms[1]).await;
    on(&shared, alice, move |_, host| {
        let died = host
            .registry
            .kill_player(a_session, Instant::now())
            .unwrap();
        host.route(died, None);
        let health = host.registry.player_health(a_session);
        assert!(
            health.is_some_and(|health| health.now <= 0.0),
            "alice lives"
        );
    })
    .await;
    let room = rooms[0];
    let back = move |host: &mut WorldHost| {
        let alive = host
            .registry
            .player_health(a_session)
            .is_some_and(|h| h.now > 0.0);
        let instance = host.registry.instance(world);
        let at = instance
            .and_then(|instance| instance.player(a_session))
            .map(|player| player.position);
        alive && at.is_some_and(|at| (at.x - room[0]).abs() < 24.0 && (at.z - room[2]).abs() < 24.0)
    };
    until(&shared, alice, "alice back at room 0", back).await;
    server.shutdown().await;
}
