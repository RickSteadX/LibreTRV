//! The sweep's Shadow Tower mode (`trv-dungeon-sweep --tower`): every room kit of the tower's
//! pool, at every difficulty, played through in a real trvd as a run of its room then a floor's
//! Pinnacle (`tower.run`, the floors in turn so that each floor's Pinnacle comes at each
//! difficulty). The player, in the run's world:
//! - arrives where the room's plan says;
//! - in each room, takes each teleporter (the Loot key at it) and checks that the server's
//!   `TeleportTo` leads to its partner's place;
//! - at each totem of its Cursed Skulls, its quest spots' then its boss spot's, starts the waves
//!   (the Loot key) and kills them (`mob.kill`) until the quest's chest falls;
//! - once the room is clear, checks that its chest (the Pinnacle's vault) and the portals of its
//!   clear were sent at their places, takes each and checks where it leads, then takes the open
//!   next portal to the Pinnacle's arrival.
//!
//! A row a run (`sweep.tsv`): the kit, floor, difficulty and seed, each check's count of its
//! planned, and why one failed, trvd's walk of each room's plan (`libretrv_world::pads::RoomCheck`)
//! among them.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use libretrv_admin::results::{PlannedPortal, TowerRoom, TowerRunReport, WorldSummary};
use libretrv_admin::{
    AccountRef, AdminClient, MobKillParams, Request, TowerDifficulty, TowerRunParams,
    WorldAssignParams, WorldCreateParams, WorldKind, WorldRef,
};
use libretrv_client::{Event, NetEvent, NetParam, Session};
use libretrv_world::tower::TowerData;

use super::{AS_PORT, Options, Player, SWEEP_ADDRESS, Seen, Trvd, allow, enter, go, stay};
use crate::folder::{private_dir, write_private};

/// How long a world change may take.
const CHANGE: Duration = Duration::from_secs(60);
/// How long a totem's waves may take to fall.
const WAVES: Duration = Duration::from_secs(120);
/// How long a portal's `TeleportTo` may take.
const TELEPORT: Duration = Duration::from_secs(3);
/// How far round the player `mob.kill` reaches at a totem.
const WAVE_REACH: f32 = 40.0;
/// How near its planned place an object or chest is sent: a prop stands at its place, an
/// object at its cell's corner.
const NEAR: f32 = 1.5;
/// How near its planned place a portal's `TeleportTo` leads.
const SAME_PLACE: f32 = 0.05;

/// The sweep's row of a run.
#[derive(Debug, Clone, Default)]
pub struct Row {
    /// The room's kit.
    pub kit: String,
    /// The floor, whose Pinnacle follows.
    pub floor: u8,
    /// The difficulty.
    pub difficulty: String,
    /// The draw's seed.
    pub seed: u64,
    /// Whether the player arrived at the room's arrival.
    pub arrived: bool,
    /// Teleporters that led to their partner's place, of those planned, in both rooms.
    pub teleporters: (usize, usize),
    /// Totems whose quests ended, of those planned, in both rooms.
    pub totems: (usize, usize),
    /// Chests sent at their places, of the rooms: the room's and the Pinnacle's vault.
    pub chests: (usize, usize),
    /// Portals of the clears sent at their places that led where planned, of those planned.
    pub exits: (usize, usize),
    /// Whether the room's next portal opened and led to the Pinnacle's arrival.
    pub next: bool,
    /// trvd's walk of the plans: why a room cannot be completed.
    pub walk: Vec<String>,
    /// Why a check failed.
    pub why: Vec<String>,
}

impl Row {
    /// Whether every check passed.
    #[must_use]
    pub fn passes(&self) -> bool {
        let all = |(done, of): (usize, usize)| done == of;
        self.arrived
            && all(self.teleporters)
            && all(self.totems)
            && all(self.chests)
            && all(self.exits)
            && self.exits.1 > 0
            && self.next
            && self.walk.is_empty()
            && self.why.is_empty()
    }

    fn tsv(&self) -> String {
        let yes = |b: bool| if b { "yes" } else { "no" };
        let of = |(done, of): (usize, usize)| format!("{done}/{of}");
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.kit,
            self.floor,
            self.difficulty,
            self.seed,
            yes(self.arrived),
            of(self.teleporters),
            of(self.totems),
            of(self.chests),
            of(self.exits),
            yes(self.next),
            if self.passes() { "pass" } else { "FAIL" },
            self.walk.join("; "),
            self.why.join("; "),
        )
    }
}

/// The table's header ([`Row`]).
pub const HEADER: &str = "kit\tfloor\tdifficulty\tseed\tarrived\tteleporters led\ttotems ended\t\
                          chests sent\tclear portals led\tnext portal led\tresult\twalk\twhy";

/// The runs: each kit of the pool at each difficulty, kit `k` at difficulty `d` on floor
/// `(k + d) % floors + 1`, so that each floor's Pinnacle comes at each difficulty once the pool
/// holds as many kits as the tower has floors.
fn plan(options: &Options) -> Vec<(String, u8, TowerDifficulty)> {
    let data = TowerData::builtin();
    let floors = u8::try_from(data.floors.len()).unwrap_or(u8::MAX).max(1);
    let kits = data.kits.iter().filter(|kit| {
        options.only.is_empty()
            || options
                .only
                .iter()
                .any(|only| only.eq_ignore_ascii_case(kit))
    });
    let difficulties = [
        TowerDifficulty::Normal,
        TowerDifficulty::Hard,
        TowerDifficulty::Ultra,
    ];
    let mut runs = Vec::new();
    for (k, kit) in kits.enumerate() {
        for (d, difficulty) in difficulties.into_iter().enumerate() {
            let floor = (k + d) % usize::from(floors) + 1;
            runs.push((kit.clone(), u8::try_from(floor).unwrap_or(1), difficulty));
        }
    }
    runs
}

/// Runs the tower sweep (module docs); returns its rows, also written to `sweep.tsv`.
///
/// # Errors
///
/// A folder, trvd or its admin socket failing; a run's own failure is its row's.
pub async fn sweep(options: &Options) -> Result<Vec<Row>> {
    private_dir(&options.out, true)?;
    if std::fs::read_dir(&options.out)?.next().is_some() {
        bail!(
            "{} is not empty: a sweep makes its run's folder new",
            options.out.display()
        );
    }
    let runs = plan(options);
    println!("{} tower runs to sweep", runs.len());
    let keys = libretrv_hc::keys::load(&libretrv_hc::keys::KeyArgs {
        install: Some(&options.install),
        protocol: &options.protocol,
        secrets: None,
        build: None,
    })?;
    let mut trvd = Trvd::start(options)?;
    let mut admin = trvd.ready().await?;
    let account = allow(&mut admin).await?;
    let player = Player {
        target: std::net::SocketAddr::from((SWEEP_ADDRESS, AS_PORT)),
        keys: keys.keys,
        version: keys.profile.version_check.value,
        account,
    };
    // The player waits in an adventure world between runs.
    let world: WorldSummary = admin
        .call_as(&Request::WorldCreate(WorldCreateParams {
            name: None,
            kind: WorldKind::Adventure,
            seed: Some(1),
            tier: Some(0),
        }))
        .await
        .context("world.create")?;
    let _: serde::de::IgnoredAny = admin
        .call_as(&Request::WorldAssign(WorldAssignParams {
            account: AccountRef::Id(account),
            world: Some(WorldRef::Id(world.id)),
        }))
        .await
        .context("world.assign")?;
    let mut rows = Vec::new();
    let (mut session, _) = enter(&player).await?;
    for (index, (kit, floor, difficulty)) in runs.into_iter().enumerate() {
        let seed = index as u64 + 1;
        let mut row = Row {
            kit: kit.clone(),
            floor,
            difficulty: difficulty.to_string(),
            seed,
            ..Row::default()
        };
        if let Err(error) = run(&mut admin, &mut session, &player, &mut row).await {
            row.why.push(format!("sweep error: {error:#}"));
            trvd.check()?;
            session.close().await;
            let _: serde::de::IgnoredAny = admin
                .call_as(&Request::WorldAssign(WorldAssignParams {
                    account: AccountRef::Id(account),
                    world: Some(WorldRef::Id(world.id)),
                }))
                .await
                .context("world.assign")?;
            (session, _) = enter(&player).await?;
        }
        println!("{}", row.tsv());
        rows.push(row);
    }
    session.close().await;
    trvd.stop();
    let mut table = format!("{HEADER}\n");
    for row in &rows {
        writeln!(table, "{}", row.tsv())?;
    }
    write_private(&options.out.join("sweep.tsv"), &table)?;
    print!("{table}");
    let passed = rows.iter().filter(|row| row.passes()).count();
    println!("{passed} of {} tower runs pass", rows.len());
    Ok(rows)
}

/// One run of `row`'s kit, floor, difficulty and seed (module docs).
async fn run(
    admin: &mut AdminClient,
    session: &mut Session,
    player: &Player,
    row: &mut Row,
) -> Result<()> {
    let request = Request::TowerRun(TowerRunParams {
        account: AccountRef::Id(player.account),
        kit: row.kit.clone(),
        floor: row.floor,
        difficulty: row.difficulty.parse()?,
        seed: row.seed,
    });
    let (report, changed) =
        tokio::join!(admin.call_as::<TowerRunReport>(&request), follow(session));
    let report = report.context("tower.run")?;
    changed?;
    let mut seen = Seen::default();
    let world = report.world;
    let Some(first) = report.rooms.first() else {
        bail!("the run has no room");
    };
    for room in &report.rooms {
        row.walk
            .extend(room.why.iter().map(|why| format!("{}: {why}", room.kit)));
    }
    let entered = session.own_position().context("no position in the entry")?;
    let entered = [entered.x, entered.y, entered.z];
    row.arrived = (0..3).all(|axis| (entered[axis] - first.arrival[axis]).abs() <= 0.6);
    if !row.arrived {
        row.why.push(format!(
            "entered at {entered:?}, not its arrival {:?}",
            first.arrival
        ));
    }
    let mut at = first.arrival;
    for (index, room) in report.rooms.iter().enumerate() {
        let last = index + 1 == report.rooms.len();
        let room_world = Visit {
            account: player.account,
            world,
        };
        at = room_world
            .room(admin, session, &mut seen, room, at, last, row)
            .await?;
    }
    Ok(())
}

/// The world change `tower.run` began, followed: the transfer, the new world's address, then the
/// login there.
async fn follow(session: &mut Session) -> Result<()> {
    let until = Instant::now() + CHANGE;
    let mut transferred = false;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            bail!("no world change came in {CHANGE:?}");
        }
        match session.poll_event_for(left).await? {
            Some(Event::WorldTransfer { .. }) => transferred = true,
            Some(Event::WorldChanged { .. }) if transferred => break,
            Some(Event::WorldChangeRefused { .. }) => bail!("the world change was refused"),
            _ => {}
        }
    }
    session
        .login()
        .await
        .context("the login in the run's world")?;
    Ok(())
}

/// The player in a run's world.
struct Visit {
    account: libretrv_admin::AccountId,
    world: libretrv_admin::WorldId,
}

impl Visit {
    /// The player's checks of `room`, which it entered at `from` (module docs); where the room's
    /// next portal took it.
    #[allow(clippy::too_many_arguments)]
    async fn room(
        &self,
        admin: &mut AdminClient,
        session: &mut Session,
        seen: &mut Seen,
        room: &TowerRoom,
        from: [f32; 3],
        last: bool,
        row: &mut Row,
    ) -> Result<[f32; 3]> {
        let kit = &room.kit;
        stay(session, seen, from, Duration::from_secs(2), |_| false).await?;
        // Its teleporters, each to its partner's place.
        for portal in &room.teleporters {
            row.teleporters.1 += 1;
            match self.take(admin, session, seen, portal).await? {
                Ok(()) => row.teleporters.0 += 1,
                Err(why) => row
                    .why
                    .push(format!("{kit}: teleporter at {:?} {why}", portal.at)),
            }
        }
        // Its totems, the boss spot's last: the waves started and killed until the quest's
        // chest falls (the room's own chest at the boss spot's).
        for totem in &room.totems {
            row.totems.1 += 1;
            let at = [
                totem.at[0] as f32 + 0.5,
                totem.at[1] as f32,
                totem.at[2] as f32 + 0.5,
            ];
            go(admin, session, seen, self.account, self.world, at).await?;
            stay(session, seen, at, Duration::from_millis(600), |_| false).await?;
            let id = seen.near(&totem.prefab, at, NEAR).unwrap_or(0);
            loot(session, id).await?;
            let (chest, place) = if totem.boss {
                (&room.chest.0, room.chest.1)
            } else {
                (&room.quest_chest, totem.rewards)
            };
            let until = Instant::now() + WAVES;
            let mut ended = false;
            while Instant::now() < until {
                let _: libretrv_admin::results::MobKillReport = admin
                    .call_as(&Request::MobKill(MobKillParams {
                        account: AccountRef::Id(self.account),
                        reach: Some(WAVE_REACH),
                        bosses: false,
                    }))
                    .await
                    .context("mob.kill")?;
                if stay(session, seen, at, Duration::from_secs(1), |seen| {
                    seen.near(chest, place, NEAR).is_some()
                })
                .await?
                {
                    ended = true;
                    break;
                }
            }
            if ended {
                row.totems.0 += 1;
            } else {
                let spot = if totem.boss { "boss" } else { "quest" };
                row.why.push(format!(
                    "{kit}: the {spot} totem at {:?} sent no chest in {WAVES:?}",
                    totem.at
                ));
            }
        }
        // Its clear: its chest, its portals, its next portal.
        row.chests.1 += 1;
        if seen.near(&room.chest.0, room.chest.1, NEAR).is_some() {
            row.chests.0 += 1;
        } else {
            row.why.push(format!(
                "{kit}: no {} sent at {:?}",
                room.chest.0, room.chest.1
            ));
        }
        for portal in &room.completions {
            row.exits.1 += 1;
            match self.take(admin, session, seen, portal).await? {
                Ok(()) => row.exits.0 += 1,
                Err(why) => row
                    .why
                    .push(format!("{kit}: clear portal at {:?} {why}", portal.at)),
            }
        }
        let Some(next) = &room.next else {
            if !last {
                row.why.push(format!("{kit}: no next portal"));
            }
            return Ok(from);
        };
        match self.take(admin, session, seen, next).await? {
            Ok(()) => {
                row.next = true;
                // Into the next room: its arrival.
                stay(session, seen, next.to, Duration::from_millis(400), |_| {
                    false
                })
                .await?;
            }
            Err(why) => {
                row.why
                    .push(format!("{kit}: next portal at {:?} {why}", next.at));
                go(admin, session, seen, self.account, self.world, next.to).await?;
            }
        }
        Ok(next.to)
    }

    /// The player takes `portal`: sent at its place (where it goes to be sent it, as a column
    /// it then holds brings it), the Loot key at it, and the `TeleportTo` it is sent leads to its
    /// planned place; why not otherwise.
    async fn take(
        &self,
        admin: &mut AdminClient,
        session: &mut Session,
        seen: &mut Seen,
        portal: &PlannedPortal,
    ) -> Result<std::result::Result<(), String>> {
        go(admin, session, seen, self.account, self.world, portal.at).await?;
        let (prefab, at) = (portal.prefab.as_str(), portal.at);
        stay(session, seen, at, Duration::from_secs(2), |seen| {
            seen.near(prefab, at, NEAR).is_some()
        })
        .await?;
        let Some(id) = seen.near(prefab, at, NEAR) else {
            return Ok(Err(format!("was not sent ({prefab})")));
        };
        let _ = session.take_teleport();
        loot(session, id).await?;
        let until = Instant::now() + TELEPORT;
        let mut led = None;
        while led.is_none() && Instant::now() < until {
            stay(session, seen, at, Duration::from_millis(200), |_| false).await?;
            led = session.take_teleport();
        }
        let Some(led) = led else {
            return Ok(Err("sent no TeleportTo".to_owned()));
        };
        let led = [led.x, led.y, led.z];
        if (0..3).any(|axis| (led[axis] - portal.to[axis]).abs() > SAME_PLACE) {
            return Ok(Err(format!("led to {led:?}, not {:?}", portal.to)));
        }
        Ok(Ok(()))
    }
}

/// The Loot key at the entity `id` (0: the nearest).
async fn loot(session: &mut Session, id: u64) -> Result<()> {
    let id = i64::try_from(id).unwrap_or(0);
    let event = NetEvent {
        name: "Loot".to_owned(),
        params: vec![NetParam::Int64(id)],
        constant: None,
    };
    session.send_net_event(&event).await?;
    Ok(())
}
