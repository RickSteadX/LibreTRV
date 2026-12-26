//! The way into the Shadow Tower (`libretrv_world::tower`).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::SystemTime;

use libretrv_store::{AccountId, Actor, TowerArrival, WorldId};
use libretrv_world::pads::Pads;
use libretrv_world::tower::{Clears, Difficulty, NO_FLOOR, NO_FLUX, Portal, Tower};
use libretrv_world::worlds::ZoneLevel;
use libretrv_world::{BlockPos, WorldError};
use tokio::sync::mpsc::UnboundedReceiver;
use tracing::{info, warn};

use crate::protocol;
use crate::server::Shared;
use crate::travel::{self, Destination};

/// A use of a station: by whom, at which cell.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Ask {
    /// An entry at its open portal.
    Enter { account: AccountId, cell: BlockPos },
    /// The window's OPEN of floor set `set` at `difficulty`, as the client sent them.
    Open {
        account: AccountId,
        cell: BlockPos,
        set: i64,
        difficulty: i64,
    },
}

/// The tower trvd serves.
pub(crate) struct Desk {
    pub(crate) tower: Arc<Tower>,
}

impl Desk {
    pub(crate) fn new(tower: Arc<Tower>) -> Self {
        Self { tower }
    }
}

/// Answers `asks` one at a time until trvd shuts down.
pub(crate) fn serve(shared: &Arc<Shared>, mut asks: UnboundedReceiver<Ask>) {
    let served = Arc::clone(shared);
    shared.tracker.spawn(async move {
        loop {
            let ask = tokio::select! {
                () = served.shutdown.cancelled() => break,
                ask = asks.recv() => ask,
            };
            match ask {
                Some(Ask::Enter { account, cell }) => enter(&served, account, cell).await,
                Some(Ask::Open {
                    account,
                    cell,
                    set,
                    difficulty,
                }) => {
                    let opened = open(&served, account, cell, set, difficulty).await;
                    let session = served.registry.in_world(account);
                    if let (Err(line), Some(session)) = (opened, session) {
                        session.post_line(protocol::system_line(session.id, &line));
                    }
                }
                None => break,
            }
        }
    });
}

/// Takes `account`'s player into the run of the open station at `cell`; a full run
/// refuses it as a world change is.
async fn enter(shared: &Arc<Shared>, account: AccountId, cell: BlockPos) {
    let (Some(desk), Some(session)) = (&shared.tower, shared.registry.in_world(account)) else {
        return;
    };
    let party = desk.tower.data().party;
    let joined = shared
        .host_of(account)
        .call_world(move |_, host| host.join_portal(account, cell, party));
    match joined.await {
        // A press while its world change is under way.
        Ok(Some((run, true))) if session.assignment().world == run => {}
        Ok(Some((run, true))) => {
            // A fresh linger for the run where its thread holds it (`crate::world_threads`).
            if let Some(instance) = shared.worlds.get(run) {
                instance.host.post_world(move |_, host| host.keep_run(run));
            }
            let _ = travel::change_world(shared, &session, Destination::Run(run)).await;
        }
        Ok(Some((_, false))) => travel::refuse(&session, protocol::WORLD_FULL),
        _ => {}
    }
}

/// Opens floor set `set` at `difficulty`, as the client sent them, at the station at `cell` for
/// `account`'s player; `Err` holds the refusal's text.
async fn open(
    shared: &Arc<Shared>,
    account: AccountId,
    cell: BlockPos,
    set: i64,
    difficulty: i64,
) -> Result<(), String> {
    let text = |key: &str| {
        let names = &shared.world_content.get().names;
        names.get(key).map_or_else(|| key.to_owned(), Clone::clone)
    };
    let no_floor = || text(NO_FLOOR);
    let desk = shared.tower.as_ref().ok_or_else(no_floor)?;
    let tower = &desk.tower;
    let station = shared
        .host_of(account)
        .call_world(move |_, host| host.tower_station(account, cell));
    let station = station.await.ok().flatten().ok_or_else(no_floor)?;
    let at = usize::try_from(difficulty).ok();
    let at = at.and_then(|at| Difficulty::ALL.get(at).copied());
    // A Pinnacle's open prefab names none: it takes any (the window leaves it free).
    let at = at.filter(|&at| tower.portal(&station.open).is_none_or(|own| own == at));
    let floor = usize::try_from(set).ok().map(|set| set + 1);
    let level = at.zip(floor).and_then(|(at, floor)| tower.level(floor, at));
    let (Some(at), Some(floor), Some(level)) = (at, floor, level.cloned()) else {
        return Err(no_floor());
    };
    info!(account = %account, floor, ?at, "a Shadow Tower station's opening asked");
    let admin = shared.chat_accounts.ids().any(|admin| admin == account);
    if !admin {
        let opens = stored_clears(shared, account)
            .await
            .opens(floor, at, now_ms());
        let rank = u8::try_from(level.levels[1]).ok().and_then(ZoneLevel::new);
        let ranked = shared.host_of(account).call_world(move |_, host| {
            rank.is_some_and(|rank| host.tier_admission(account, rank).is_ok())
        });
        if !opens || ranked.await != Ok(true) {
            return Err(no_floor());
        }
    }
    let portal = Portal {
        run: None,
        floor,
        difficulty: at,
        levels: level.levels,
        opener: String::new(),
        members: BTreeSet::new(),
        closed: station.closed,
    };
    // The station's own thread: its opener may leave it while the run is made.
    let lobby = shared.host_of(account);
    let begun = lobby.call_world(move |_, host| host.begin_portal(account, cell, portal));
    let Ok(Some(world)) = begun.await else {
        return Err(no_floor());
    };
    let flux = tower.data().flux.clone();
    let cost = u64::try_from(level.flux).unwrap_or_else(|_| {
        warn!(
            floor,
            ?at,
            flux = level.flux,
            "floor_sets' flux is below 0; nothing can pay it"
        );
        u64::MAX
    });
    let fee = move |back| {
        let flux = flux.clone();
        let charge = move |store: &mut _, host: &mut crate::world::host::WorldHost| {
            host.charge(store, account, &flux, cost, back)
        };
        shared.host_of(account).call_world(charge)
    };
    let opened = if fee(false).await == Ok(true) {
        let zone = u8::try_from(level.levels[0]).ok().and_then(ZoneLevel::new);
        let label = format!("floor{floor}-{at:?}").to_ascii_lowercase();
        let tower = Arc::clone(tower);
        let plan = move |marks: &[TowerArrival], seed| tower.run(floor, at, seed, marks);
        let run = open_run(shared, label, zone, None, plan).await;
        if run.is_err() {
            let _ = fee(true).await;
        }
        run.map_err(|_| no_floor())
    } else {
        Err(text(NO_FLUX))
    };
    let (run, path) = (opened.as_ref().ok().copied(), station.open);
    let stands = move |store: &mut _, host: &mut crate::world::host::WorldHost| {
        host.open_portal(store, world, cell, run, &path);
    };
    let _ = lobby.call_world(stands).await;
    let run = opened?;
    info!(account = %account, world = %run, floor, ?at, "a Shadow Tower station opened");
    Ok(())
}

/// The run `plan` makes of the store's arrivals ([`stored_arrivals`]) and `seed`, else a seed of
/// the clock, off the async runtime, served at the zone level `zone` and named `label`.
/// `Err` holds the refusal's code.
async fn open_run(
    shared: &Arc<Shared>,
    label: String,
    zone: Option<ZoneLevel>,
    seed: Option<u64>,
    plan: impl FnOnce(&[TowerArrival], u64) -> Result<Pads, WorldError> + Send + 'static,
) -> Result<WorldId, i32> {
    let marks = stored_arrivals(shared).await;
    let seed = seed.unwrap_or_else(|| now_ms().cast_unsigned());
    let pads = tokio::task::spawn_blocking(move || plan(&marks, seed)).await;
    let pads = match pads {
        Ok(Ok(pads)) => pads,
        Ok(Err(error)) => {
            warn!(label, %error, "a Shadow Tower run cannot be planned");
            return Err(protocol::WORLD_NOT_FOUND);
        }
        Err(_) => return Err(protocol::WORLD_NOT_FOUND),
    };
    let rooms = pads.runs().iter().map(|room| (room.arrival, room.exit));
    let (rooms, kits) = (rooms.collect::<Vec<_>>(), pads.profile());
    info!(label, %kits, arrivals_and_exits = ?rooms, "a Shadow Tower run planned");
    Ok(travel::serve_run(shared, pads, label, zone).await?.world.id)
}

/// The arrivals the store keeps (`!arrival`); none when they cannot be read.
async fn stored_arrivals(shared: &Shared) -> Vec<TowerArrival> {
    let read = shared.store.call(|store| store.worlds().arrivals()).await;
    read.unwrap_or_else(|_| Ok(Vec::new()))
        .unwrap_or_else(|error| {
            warn!(%error, "the tower's arrivals cannot be read");
            Vec::new()
        })
}

const NO_TOWER: &str = "This server has no Shadow Tower.";

/// `!dungeon` of `account`'s admin: into a run of one room of the tower's kit
/// `kit` at `difficulty`, free and past every lock ([`Tower::kit_run`]); without a kit of the
/// tower, the kits' names. The outcome for the log, and the answer.
pub(crate) async fn dungeon_line(
    shared: &Arc<Shared>,
    account: AccountId,
    kit: Option<String>,
    difficulty: Difficulty,
) -> (&'static str, String) {
    let Some(desk) = &shared.tower else {
        return ("no tower", NO_TOWER.to_owned());
    };
    let names = desk.tower.kit_names();
    let kit = kit.and_then(|kit| names.iter().find(|name| name.eq_ignore_ascii_case(&kit)));
    let Some(kit) = kit.map(|kit| (*kit).to_owned()) else {
        return ("listed", format!("!dungeon takes {}.", names.join(", ")));
    };
    let Some(session) = shared.registry.in_world(account) else {
        return ("not in a world", "You are not in a world.".to_owned());
    };
    let zone = desk.tower.level(1, difficulty).map(|level| level.levels[0]);
    let zone = zone
        .and_then(|level| u8::try_from(level).ok())
        .and_then(ZoneLevel::new);
    let (tower, name) = (Arc::clone(&desk.tower), kit.clone());
    let label = format!("{kit}-{difficulty:?}").to_ascii_lowercase();
    let plan = move |marks: &[TowerArrival], seed| tower.kit_run(&name, difficulty, seed, marks);
    let changed = match open_run(shared, label, zone, None, plan).await {
        Ok(world) => travel::change_world(shared, &session, Destination::Run(world)).await,
        Err(code) => Err(code),
    };
    match changed {
        Ok(()) => ("opened", format!("Into a run of {kit} at {difficulty:?}.")),
        Err(_) => (
            "refused",
            format!("No run of {kit} can be made; see trvd's log."),
        ),
    }
}

/// `tower.run` of an admin (the dungeon sweep): `account`'s player into a run
/// of the pool's kit `kit`, then floor `floor`'s Pinnacle, at `difficulty`, drawn by `seed`
/// ([`Tower::kit_floor_run`]), free and past every lock.
pub(crate) async fn sweep_run(
    shared: &Arc<Shared>,
    account: AccountId,
    kit: String,
    floor: usize,
    difficulty: Difficulty,
    seed: u64,
) -> Result<(WorldId, Vec<libretrv_admin::results::TowerRoom>), String> {
    let desk = shared.tower.as_ref().ok_or_else(|| NO_TOWER.to_owned())?;
    let session = shared.registry.in_world(account);
    let session = session.ok_or_else(|| "the player is in no world".to_owned())?;
    let zone = desk
        .tower
        .level(floor, difficulty)
        .map(|level| level.levels[0]);
    let zone = zone
        .and_then(|level| u8::try_from(level).ok())
        .and_then(ZoneLevel::new);
    let label = format!("{kit}-{floor}-{difficulty:?}").to_ascii_lowercase();
    let (tower, content) = (Arc::clone(&desk.tower), shared.world_content.get());
    let rooms = Arc::new(std::sync::Mutex::new(Vec::new()));
    let planned = Arc::clone(&rooms);
    let plan = move |marks: &[TowerArrival], seed| {
        let pads = tower.kit_floor_run(&kit, floor, difficulty, seed, marks)?;
        let checks = (0..pads.runs().len()).map(|room| room_report(&pads, room, &content));
        *planned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = checks.flatten().collect();
        Ok(pads)
    };
    let world = open_run(shared, label, zone, Some(seed), plan).await;
    let world = world.map_err(|_| "no such run can be made; see trvd's log".to_owned())?;
    travel::change_world(shared, &session, Destination::Run(world))
        .await
        .map_err(|code| format!("the world change was refused ({code})"))?;
    let rooms = std::mem::take(
        &mut *rooms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    Ok((world, rooms))
}

/// Room `room` of `pads` as `tower.run` reports it ([`Pads::check`]).
fn room_report(
    pads: &Pads,
    room: usize,
    content: &libretrv_world::WorldContent,
) -> Option<libretrv_admin::results::TowerRoom> {
    use libretrv_admin::results::{PlannedPortal, TowerRoom, TowerTotem};
    use libretrv_world::dungeon_runs::Prop;
    let data = &content.data;
    let check = pads.check(room, data)?;
    let planned = |portal: &libretrv_world::dungeon_runs::Portal| PlannedPortal {
        prefab: data.prop_prefab(portal.prop).to_owned(),
        at: portal.at,
        to: portal.to,
        by_boss: false,
        open: false,
    };
    let run = &pads.runs()[room];
    let next = run
        .next
        .as_ref()
        .zip(check.next)
        .map(|((_, open), (at, to))| PlannedPortal {
            prefab: open.clone(),
            at,
            to: to.unwrap_or(at),
            by_boss: false,
            open: false,
        });
    Some(TowerRoom {
        kit: pads.rooms()[room].kit.name.clone(),
        arrival: check.arrival,
        totems: check
            .totems
            .iter()
            .map(|&(at, boss)| TowerTotem {
                prefab: data.prop_prefab(Prop::Skulls).to_owned(),
                at,
                boss,
                rewards: run.skulls.rewards_at(at),
            })
            .collect(),
        quest_chest: data.prop_prefab(Prop::QuestChest).to_owned(),
        teleporters: check.portals.teleporters.iter().map(planned).collect(),
        completions: check.portals.quest.iter().map(planned).collect(),
        next,
        chest: (data.prop_prefab(check.chest_prop).to_owned(), check.chest),
        why: check.why,
    })
}

/// What `!arrival` does: marks its admin's cell as its run's room's arrival, lists the marks, or
/// drops a kit's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ArrivalLine {
    Mark,
    List,
    Drop(String),
}

/// `!arrival` of `account`'s admin: a mark ([`Tower::mark`], off the async
/// runtime) is stored, audited as the server naming the account, and acts on later runs. The
/// outcome for the log, and the answer.
pub(crate) async fn arrival_line(
    shared: &Shared,
    account: AccountId,
    line: ArrivalLine,
) -> (&'static str, String) {
    let Some(desk) = &shared.tower else {
        return ("no tower", NO_TOWER.to_owned());
    };
    let note = format!("in chat by account:{}", account.0);
    let done = match line {
        ArrivalLine::List => {
            let stored = stored_arrivals(shared).await.into_iter();
            let stored = stored.map(|mark| format!("{mark} (stored)"));
            let yaml = desk.tower.data().arrivals.iter().map(ToString::to_string);
            let marks: Vec<String> = stored.chain(yaml).collect();
            let marks = if marks.is_empty() {
                "none".to_owned()
            } else {
                marks.join("; ")
            };
            return (
                "listed",
                format!("Arrivals, a kit's first acting: {marks}."),
            );
        }
        ArrivalLine::Mark => {
            let here = shared
                .host_of(account)
                .call_world(move |_, host| host.run_here(account));
            let Ok(Some((pads, at))) = here.await else {
                return ("not in a room", NOT_IN_A_ROOM.to_owned());
            };
            // Its pieces' cells may be read anew.
            let tower = Arc::clone(&desk.tower);
            let mark = tokio::task::spawn_blocking(move || tower.mark(&pads, at)).await;
            let mark = match mark.ok().flatten() {
                Some(Ok(mark)) => mark,
                Some(Err(piece)) => {
                    let line =
                        format!("This room places {piece} more than once; stand in another piece.");
                    return ("piece repeated", line);
                }
                None => return ("not in a room", NOT_IN_A_ROOM.to_owned()),
            };
            shared
                .store
                .call(move |store| {
                    let stored = store.worlds().mark_arrival(Actor::server(), &mark, &note);
                    stored.map(|()| marked(&mark))
                })
                .await
        }
        ArrivalLine::Drop(kit) => {
            let names = desk.tower.kit_names();
            let Some(kit) = names.iter().find(|name| name.eq_ignore_ascii_case(&kit)) else {
                return (
                    "listed",
                    format!("!arrival drop takes {}.", names.join(", ")),
                );
            };
            let kit = (*kit).to_owned();
            shared
                .store
                .call(move |store| {
                    let dropped = store.worlds().drop_arrival(Actor::server(), &kit, &note);
                    dropped.map(|dropped| {
                        if dropped {
                            ("dropped", format!("Dropped the stored arrival of {kit}."))
                        } else {
                            ("nothing to drop", format!("{kit} has no stored arrival."))
                        }
                    })
                })
                .await
        }
    };
    match done {
        Ok(Ok(answer)) => answer,
        Ok(Err(error)) => {
            warn!(%error, "a tower arrival cannot be stored");
            ("not stored", "Not stored; see trvd's log.".to_owned())
        }
        Err(_) => ("shutting down", "trvd is shutting down.".to_owned()),
    }
}

const NOT_IN_A_ROOM: &str = "Stand in a Shadow Tower run's room.";

/// The answer to `mark`, stored by `!arrival`, which the log gets too.
fn marked(mark: &TowerArrival) -> (&'static str, String) {
    info!(%mark, "a tower arrival marked, a line for shadow_tower.yaml's arrivals");
    let keep = format!(
        "to keep it, put the line \"  - {mark}\" under \"arrivals:\" in shadow_tower.yaml (in place \
         of \"arrivals: []\" while it is empty)"
    );
    let kit = &mark.kit;
    (
        "marked",
        format!("{kit}'s runs made from now on arrive here; {keep}"),
    )
}

/// `!floor N`: an admin's opens floor N, 1 to the tower's floors, at the nearest closed station
/// within reach at its difficulty; any other player's is refused with
/// [`NO_FLOOR`]. The system line that answers it, `None` for another line or no tower.
pub(crate) async fn floor_line(
    shared: &Arc<Shared>,
    account: AccountId,
    text: &str,
) -> Option<String> {
    let desk = shared.tower.as_ref()?;
    let mut words = text.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("!floor") {
        return None;
    }
    let names = &shared.world_content.get().names;
    let refused = names.get(NO_FLOOR).map_or(NO_FLOOR, String::as_str);
    if !shared.chat_accounts.ids().any(|admin| admin == account) {
        return Some(refused.to_owned());
    }
    let floors = desk.tower.data().floors.len();
    let floor = words.next().and_then(|word| word.parse().ok());
    let floor = floor.filter(|floor| (1..=floors).contains(floor) && words.next().is_none());
    let Some(floor) = floor else {
        return Some(format!("Usage: !floor <1 to {floors}>"));
    };
    let tower = Arc::clone(&desk.tower);
    let near = shared
        .host_of(account)
        .call_world(move |_, host| host.station_near(account, &tower));
    let Ok(Some((cell, at))) = near.await else {
        return Some("Stand at a closed station of the Shadow Tower's lobby.".to_owned());
    };
    let set = i64::try_from(floor - 1).unwrap_or(0);
    Some(match open(shared, account, cell, set, at as i64).await {
        Ok(()) => format!("Floor {floor} opens at this station."),
        Err(line) => line,
    })
}

/// The floors `account` cleared, as the store keeps them; none when it cannot be read.
async fn stored_clears(shared: &Shared, account: AccountId) -> Clears {
    let read = shared
        .host_of(account)
        .call_world(move |store, host| host.stored_clears(store, account));
    read.await.unwrap_or_default()
}

/// The wall clock, Unix milliseconds, which the tower's weeks go by, and the registry's (crafting's
/// resets, the store's books) keeps to ([`libretrv_world::Registry::follow_system_clock`]).
pub(crate) fn now_ms() -> i64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    i64::try_from(since.map_or(0, |since| since.as_millis())).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use libretrv_content::dungeon::{
        Joint, Kit, PieceCell, PieceCells, PieceObject, PieceSwitch, SWITCHABLE_PORTAL,
    };
    use libretrv_content::tables::{FloorLevel, FloorSet, FloorSets};
    use libretrv_store::{AccountId, Actor, Store};
    use libretrv_world::tower::{Tower, TowerData};
    use libretrv_world::{EntityId, SessionId};

    use crate::world::host::{Join, Seat, WorldHost, outbox};

    /// The built-in tower data's tower of one made-up room everywhere, a Normal station in it,
    /// its floors free.
    fn station_tower() -> Arc<Tower> {
        let data = TowerData::builtin().clone();
        let kits = crate::world::host::tests::one_room_kits();
        let mut room = Kit::clone(&kits.list()[0]);
        let shape = Arc::make_mut(&mut room.pieces[0].shape);
        shape.tags = [(1, [6, 1, 2]), (3, [2, 1, 6]), (4, [4, 1, 6])]
            .map(|(number, pos)| Joint {
                number,
                turns: 0,
                pos,
            })
            .to_vec();
        let (open, closed) = (data.portals[0].clone(), "placeable/portal/zq_closed");
        let mut record = vec![0x08, u8::try_from(open.len()).unwrap()];
        record.extend(open.bytes().chain([0x1E, 0x08]));
        record.push(u8::try_from(closed.len()).unwrap());
        record.extend(closed.bytes().chain([0x1E]));
        let pos = [3, 1, 0];
        let floor = (0..9).flat_map(|x| (0..9).map(move |z| [x, 0, z]));
        let cells = PieceCells {
            cells: floor
                .map(|pos| PieceCell {
                    pos,
                    kind: 21,
                    data: 0,
                })
                .collect(),
            objects: vec![PieceObject {
                pos,
                prefab: open,
                turns: 0,
                tilt: 0,
            }],
            switches: vec![PieceSwitch {
                cell: PieceCell {
                    pos,
                    kind: SWITCHABLE_PORTAL,
                    data: 0,
                },
                record,
            }],
            ..PieceCells::default()
        };
        let mut pieces = libretrv_world::dungeons::MemoryPieces::new();
        pieces.insert(room.pieces[0].shape.path.clone(), cells);
        let pool = data.kits.iter().map(|name| Kit {
            name: name.clone(),
            ..room.clone()
        });
        let kits = libretrv_world::dungeons::Kits::new(pool.collect(), Arc::new(pieces), &[]);
        let sets = data.floors.iter().map(|floor| FloorSet {
            boss: floor.set.clone(),
            name: String::new(),
            levels: vec![FloorLevel::default(); 3],
        });
        let sets = FloorSets {
            sets: sets.collect(),
            ..FloorSets::default()
        };
        Arc::new(Tower::new(data, &sets, &kits, |_| Ok(room.clone())).unwrap())
    }

    /// A station whose opener leaves the lobby while the run is being made still opens on it, each
    /// world on a thread of its own.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn station_opens_without_its_opener() {
        let dir = tempfile::tempdir().unwrap();
        let keys = libretrv_frame::FramingKeys::new([1; 16], [2; 16]);
        let server = crate::ServerBuilder::new(keys, "TEST-1")
            .store_path(dir.path().join("trvd.db"))
            .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
            .tower(station_tower())
            .start()
            .await
            .unwrap();
        let shared = Arc::clone(&server.shared);
        let allow = |store: &mut Store| {
            let admin = Actor::Admin { uid: 1, pid: 1 };
            let opener = store.accounts().allow(admin, "test-glyph-opener", None);
            opener.unwrap().id
        };
        let account: AccountId = shared.store.call(allow).await.unwrap();
        // An admin's opening passes every lock.
        shared.chat_accounts.set([account]);
        let lobby = crate::travel::serve_lobby(&shared).await.unwrap();
        let (world, session) = (lobby.world.id, SessionId(1));
        let join = Join {
            world,
            session,
            account,
            entity: EntityId(41),
            outbox: outbox().0,
            map: None,
            seat: Seat::Puppet { visible: true },
            embedded: Vec::new(),
            shown_name: None,
            clock: None,
            started: None,
        };
        let joined = move |store: &mut Store, host: &mut WorldHost| host.join(store, join).is_ok();
        assert!(lobby.host.call_world(joined).await.unwrap());
        shared.worlds.entered(session, account, &lobby);
        let cell = shared.tower.as_ref().unwrap().tower.stations()[0].cell;
        // The run waits for the creation lock, and the opener goes meanwhile.
        let creating = shared.worlds.creation_lock().lock().await;
        let opening = tokio::spawn({
            let shared = Arc::clone(&shared);
            async move { super::open(&shared, account, cell, 0, 0).await }
        });
        let station = async || {
            let portal = move |_: &mut Store, host: &mut WorldHost| {
                let portal = host.registry().portal(world, cell);
                portal.map(|portal| portal.run.is_some())
            };
            lobby.host.call_world(portal).await.unwrap()
        };
        while station().await.is_none() {
            assert!(!opening.is_finished(), "{:?}", opening.await);
            tokio::task::yield_now().await;
        }
        shared.worlds.left(session);
        drop(creating);
        assert_eq!(opening.await.unwrap(), Ok(()));
        assert_eq!(station().await, Some(true));
        // Its cell's record names its open portal, by which the client takes it as open.
        let named = move |_: &mut Store, host: &mut WorldHost| {
            let instance = host.registry().instance(world).unwrap();
            let body = instance.body_at(cell).unwrap();
            let record = libretrv_content::binfab::parse_sections(&body);
            let linked = record.sections[0].get(1).cloned();
            let object = instance.objects().find(|object| object.cell == cell);
            let entity = object.and_then(|object| object.entity).unwrap();
            linked == Some(libretrv_content::binfab::Value::Fixed64(entity.0))
        };
        assert!(lobby.host.call_world(named).await.unwrap());
        server.shutdown().await;
    }
}
