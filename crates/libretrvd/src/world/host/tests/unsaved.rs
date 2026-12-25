//! What a leave could not write goes with the account's seat to the store thread's host
//! (`unsaved`). Hosts sit on their own connections to one database file, as world threads have
//! them. Writes are made to fail by a lock another connection holds.

use std::path::Path;

use libretrv_store::StoreOptions;
use libretrv_world::Progress;

use super::*;

/// A host on a connection of its own to the database at `path`: a world thread's, with the hub
/// (`world`), or the store thread's, with none. Its writes give up after 20 ms of a lock held
/// elsewhere. The hub has a plot, its lot at (96, 64).
pub(super) fn host_on(path: &Path, world: bool) -> (Store, WorldHost, Option<WorldId>) {
    let mut options = StoreOptions::default();
    options.busy_timeout = Duration::from_millis(20);
    let mut store = Store::open_with(path, options).unwrap();
    let content = tables::placeholder();
    let classes = ClassNumbering::observed(&content.classes);
    let radius = Some(libretrv_world::provisional::DEFAULT_INTEREST_RADIUS);
    let grounds = AdventureGrounds::blank();
    let ids = EntityIds::new(FIRST_ID);
    if !world {
        let host = WorldHost::empty(
            content,
            synthetic(),
            classes,
            radius,
            None,
            grounds,
            None,
            ids,
        )
        .unwrap();
        return (store, host, None);
    }
    let (entry, map) = plotted_hub([96, 64], &content.blocks, None);
    let (host, worlds) = WorldHost::start(
        &mut store,
        content,
        entry,
        classes,
        radius,
        Some(map),
        grounds,
        None,
        ids,
    )
    .unwrap();
    let hub = worlds[0].world.id;
    (store, host, Some(hub))
}

pub(super) fn join(
    host: &mut WorldHost,
    store: &mut Store,
    world: WorldId,
    session: u64,
    account: AccountId,
) {
    let (outbox, _reader) = outbox();
    let join = Join {
        world,
        session: SessionId(session),
        account,
        entity: EntityId(40 + session),
        outbox,
        map: None,
        seat: Seat::Client,
        embedded: Vec::new(),
        shown_name: None,
        clock: None,
        started: None,
    };
    host.join(store, join).unwrap();
}

fn swap(host: &mut WorldHost, session: u64, from: usize, to: usize) {
    let request = InventoryRequest::Swap {
        container: ContainerKind::Build,
        from,
        to,
        count: 9_999,
    };
    (host.inventory_request(SessionId(session), request, Instant::now())).unwrap();
}

/// Holds the database's write lock until dropped: every write of the hosts fails meanwhile.
pub(super) struct Blocked(rusqlite::Connection);

impl Blocked {
    pub(super) fn new(path: &Path) -> Self {
        let lock = rusqlite::Connection::open(path).unwrap();
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        Self(lock)
    }
}

impl Drop for Blocked {
    fn drop(&mut self) {
        self.0.execute_batch("ROLLBACK").unwrap();
    }
}

/// Player P moves a block stack in world A; its leave cannot write, and neither can the store
/// thread at first. The seat waits until the store thread wrote the rows; world B then loads the
/// moved stack, and world A's later flushes write nothing of P's over B's.
#[test]
fn failed_leave_hands_off_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let (mut a_store, mut a, hub) = host_on(&path, true);
    let (mut b_store, mut b, _) = host_on(&path, true);
    let (mut s_store, mut s, _) = host_on(&path, false);
    let hub = hub.unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let alice = (s_store
        .accounts()
        .allow(admin, "test-glyph-alice", Some("Alice")))
    .unwrap()
    .id;
    let block = a
        .entry
        .starter_items()
        .into_iter()
        .find_map(|(kind, at, stack)| {
            (kind == ContainerKind::Build && at == 0).then_some(stack.prefab)
        });
    let block = block.expect("a starter block in slot 0");
    assert!(
        a.entry.starter_items().len() < 53,
        "slots 53 and 54 stay empty"
    );

    join(&mut a, &mut a_store, hub, 1, alice);
    swap(&mut a, 1, 0, 53);
    let blocked = Blocked::new(&path);
    a.leave(&mut a_store, SessionId(1));
    let unsaved = a.hand_over(alice).expect("the leave left rows unsaved");
    let seats = Arc::new(tokio::sync::Mutex::new(()));
    let seat = Arc::clone(&seats).try_lock_owned().unwrap();
    s.carry(&mut s_store, unsaved, Some(seat));
    assert!(seats.try_lock().is_err(), "the seat waits for the write");
    drop(blocked);
    s.flush_due(&mut s_store, Instant::now());
    assert!(seats.try_lock().is_ok(), "written, the seat goes back");

    join(&mut b, &mut b_store, hub, 2, alice);
    swap(&mut b, 2, 53, 54);
    b.flush_due(&mut b_store, Instant::now());
    a.flush_all(&mut a_store).unwrap();
    s.flush_all(&mut s_store).unwrap();
    let held: Vec<u32> = (s_store.items().load(alice).unwrap().into_iter())
        .filter(|row| row.container == ContainerKind::Build.index() && row.prefab == block)
        .map(|row| row.slot)
        .collect();
    assert_eq!(held, [54], "the stack is where world B put it, once");
}

/// A build whose save fails at the leave goes with the seat too: the next world's claim raises it as
/// the player left it, and nothing is saved over it later.
#[test]
fn failed_leave_hands_off_cornerstone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let (mut a_store, mut a, hub) = host_on(&path, true);
    let (mut b_store, mut b, _) = host_on(&path, true);
    let (mut s_store, mut s, _) = host_on(&path, false);
    let hub = hub.unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let alice = (s_store.accounts())
        .allow(admin, "test-glyph-alice", Some("Alice"))
        .unwrap()
        .id;
    let claim = |host: &mut WorldHost, store: &mut Store, session| {
        let plot = host.registry().instance(hub).unwrap().plots().next();
        let plot = plot.unwrap().id;
        host.claim_plot(store, SessionId(session), plot).unwrap();
        host.think(store, Instant::now() + Duration::from_secs(30));
    };
    let content = Arc::clone(a.registry().content());
    let block = Block::Palette(content.blocks.ids_of_path(tables::PLACEHOLDER_BLOCKS[3])[0]);
    let cell = BlockPos::new(100, 42, 68);

    join(&mut a, &mut a_store, hub, 1, alice);
    claim(&mut a, &mut a_store, 1);
    a.edit_block(SessionId(1), cell, block).unwrap();
    let blocked = Blocked::new(&path);
    a.leave(&mut a_store, SessionId(1));
    let unsaved = a
        .hand_over(alice)
        .expect("the leave left the build unsaved");
    let seats = Arc::new(tokio::sync::Mutex::new(()));
    let seat = Arc::clone(&seats).try_lock_owned().unwrap();
    s.carry(&mut s_store, unsaved, Some(seat));
    // A reset of the profile leaves the cornerstones, and so this save and its seat.
    s.discard_unsaved(alice);
    assert!(seats.try_lock().is_err(), "the seat waits for the write");
    drop(blocked);
    s.flush_due(&mut s_store, Instant::now());
    assert!(seats.try_lock().is_ok(), "written, the seat goes back");

    join(&mut b, &mut b_store, hub, 2, alice);
    claim(&mut b, &mut b_store, 2);
    assert_eq!(b.registry().instance(hub).unwrap().block_at(cell), block);
    let saved = b_store.cornerstones().latest(alice, 0).unwrap();
    a.flush_all(&mut a_store).unwrap();
    assert_eq!(b_store.cornerstones().latest(alice, 0).unwrap(), saved);
}

/// A reset of the profile forgets what a leave left unsaved on the store thread, its class
/// progress too, and gives the seat back: nothing comes back over the wipe.
#[test]
fn reset_discards_handed_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let (mut a_store, mut a, hub) = host_on(&path, true);
    let (mut s_store, mut s, _) = host_on(&path, false);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let alice = (s_store
        .accounts()
        .allow(admin, "test-glyph-alice", Some("Alice")))
    .unwrap()
    .id;
    join(&mut a, &mut a_store, hub.unwrap(), 1, alice);
    a.progress_later(alice, 0, Progress::stored(7, 0, 0));
    let blocked = Blocked::new(&path);
    a.leave(&mut a_store, SessionId(1));
    let unsaved = a.hand_over(alice).expect("the leave left rows unsaved");
    let seats = Arc::new(tokio::sync::Mutex::new(()));
    s.carry(
        &mut s_store,
        unsaved,
        Arc::clone(&seats).try_lock_owned().ok(),
    );
    drop(blocked);

    // The reset's job on the store thread's host (`admin::reset_profile`).
    assert!(s.discard_unsaved(alice));
    assert!(seats.try_lock().is_ok(), "the seat goes back");
    s_store.profile().reset(admin, alice).unwrap();
    s.flush_all(&mut s_store).unwrap();
    a.flush_all(&mut a_store).unwrap();
    assert!(s_store.items().load(alice).unwrap().is_empty());
    assert!(s_store.profile().load(alice).unwrap().characters.is_empty());
}

/// Class progress whose write failed keeps a host with no player flushing, and a join reads it
/// over the store's older level.
#[test]
fn pending_progress_reaches_next_join() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.host.flush_all(&mut f.store).unwrap();
    assert!(!f.host.unsaved());
    // A kill's level, its write failed: it waits.
    f.host.progress_later(alice, 0, Progress::stored(7, 0, 0));
    assert!(f.host.unsaved(), "the host keeps its flushes for it");
    let _ = f.join(1, alice, 41);
    let knight = f.host.classes.class(0).unwrap();
    let progress = f.host.registry().player_progress(SessionId(1)).unwrap();
    assert_eq!(progress[&knight].level, 7);
}
