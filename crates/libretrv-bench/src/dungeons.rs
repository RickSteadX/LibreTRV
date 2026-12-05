//! The dungeon sweep (`trv-dungeon-sweep`): every overworld dungeon kit spawned in a real trvd,
//! its boss killed, and what a test-client player standing at it was sent, checked against the
//! dungeon's portal plan.
//!
//! The sweep starts its own trvd on [`SWEEP_ADDRESS`] with a trvd.yaml of the kits' folders,
//! loads the kits as trvd does (`libretrv_world::dungeons::Kits`) and takes those of the draw:
//! every class trvd places in an adventure world (a large dungeon, a lair, a recipe lair). Each
//! kit goes to the lowest tier above Novice whose world holds a zone of one of its biomes (Novice
//! when only it does), into a hex of that biome round the spawn (`world.dungeon_place`), while
//! the world is empty. Then one player enters the world and, dungeon by dungeon:
//! - stands at its boss's spot (`world.tp`, then its movement there), which wakes it and stands
//!   its teleporters;
//! - kills its boss (`mob.kill`, the dungeon's bosses alone);
//! - waits for the portals its quest's end stands, then goes to each one not yet sent and
//!   waits for it there, as a column it now holds brings it.
//!
//! A row per kit (`sweep.tsv` in the run's folder, printed too): the kit, its class and biome,
//! whether its exit portal stood and was sent, whether its boss room is sealed (no walk from the
//! open air meets the boss's spot, `libretrv_world::dungeon_reach`) and whether a linked portal
//! leads into it, and why a check failed.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use libretrv_admin::results::{
    AccountSummary, DungeonPlaced, MobKillReport, PlannedPortal, WorldSummary,
};
use libretrv_admin::{
    AccountAllowParams, AccountRef, AdminClient, DisplayName, GlyphAccountId, ImportSkipParams,
    MobKillParams, Request, WorldAssignParams, WorldCreateParams, WorldDungeonPlaceParams,
    WorldKind, WorldRef, WorldTpParams,
};
use libretrv_client::{ClientConfig, Event, FramingKeys, Movement, Session, TestIdentity, Vec3};
use libretrv_content::dungeon::{KitLimits, load_archive, load_kits, load_lairs};
use libretrv_world::adventure::dungeons::MAP_RINGS;
use libretrv_world::data::KitData;
use libretrv_world::dungeons::{FilePieces, KitClass, Kits};
use libretrv_world::worlds::{Biome, TierWorld, ZoneLevel};
use libretrv_world::zones::Hex;
use libretrv_world::{AdventureGround, ShellTemplate};

use crate::column::synthetic_entry;
use crate::folder::{private_dir, write_private};

pub mod tower;

/// The sweep trvd's address: loopback, apart from the bench's and the live server's.
pub const SWEEP_ADDRESS: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 4);
/// Its AS port; the worlds' follow from [`WORLD_PORT_BASE`].
pub const AS_PORT: u16 = 28_560;
/// Its first world port.
pub const WORLD_PORT_BASE: u16 = 28_601;

/// The highest tier of an adventure world (`world.create`).
const TIER_MAX: u8 = libretrv_admin::WORLD_TIER_MAX;
/// The made-up Glyph id of the sweep's player.
const GLYPH: u64 = 900_000_000_004_001;
/// How long trvd may take to start: it reads every kit.
const START: Duration = Duration::from_secs(600);
/// How long a dungeon may take to wake once its player stands at its boss: past the 60 s a dungeon
/// stays awake once its player left (data/tuning.yaml `dungeons.sleep_after_ms`), since a boss
/// that finds no room under the world's `max_mobs` waits for the dungeons the sweep left awake to
/// sleep (`libretrv_world::instance`, the dungeon's wake).
const WAKE: Duration = Duration::from_secs(75);
/// How long its quest portals may take after its boss's death: the dungeons are looked at
/// every `dungeons.check` (data/tuning.yaml).
const CLEAR: Duration = Duration::from_secs(6);
/// How long a portal not yet sent may take once the player stands at it.
const LATE: Duration = Duration::from_secs(4);
/// How far a seen entity may stand from a planned place and still be it.
const SAME_PLACE: f32 = 0.05;
/// How far from the player `mob.kill` reaches for the boss.
const KILL_REACH: f32 = 24.0;

/// What a sweep is given.
#[derive(Debug, Clone)]
pub struct Options {
    /// The trvd binary.
    pub trvd: PathBuf,
    /// The install's `Live` folder.
    pub install: PathBuf,
    /// The repo's `protocol/` folder.
    pub protocol: PathBuf,
    /// `world.dungeons`.
    pub dungeons: Option<PathBuf>,
    /// `world.dungeon_archive`.
    pub archive: Option<PathBuf>,
    /// `world.lairs`.
    pub lairs: Option<PathBuf>,
    /// The run's folder, made new.
    pub out: PathBuf,
    /// The kits to sweep, by name; every kit of the draw when empty.
    pub only: Vec<String>,
    /// Every event live (`world.live_events`), so that the events' kits are drawn too.
    pub events: bool,
}

/// A kit to sweep: its name, class and the biome and tier it goes to.
#[derive(Debug, Clone)]
struct Planned {
    kit: String,
    class: KitClass,
    /// The tiers and biomes it may go to, in the order they are tried: tiers above Novice from
    /// the lowest, then Novice; in each, the kit's biomes its world holds.
    places: Vec<(u8, Biome)>,
    /// The hexes it was tried in, in its first place.
    tried: Vec<Hex>,
}

impl Planned {
    fn tier(&self) -> u8 {
        self.places[0].0
    }

    fn biome(&self) -> Biome {
        self.places[0].1
    }

    /// Its row once it fits in none of its places, with the last refusal `why`.
    fn unplaced(&self, why: &str) -> Row {
        Row {
            kit: self.kit.clone(),
            class: format!("{:?}", self.class).to_lowercase(),
            biome: self.biome().name().to_owned(),
            tier: self.tier(),
            why: if why.is_empty() {
                "no hex of its biomes in any tier's world".to_owned()
            } else {
                format!("fits in no hex of its biomes in any tier's world: {why}")
            },
            ..Row::default()
        }
    }
}

/// The order the tiers' worlds are swept in: above Novice from the lowest, then Novice.
fn tier_order(tier: u8) -> u8 {
    if tier == 0 { u8::MAX } else { tier }
}

/// The sweep's row of a kit.
#[derive(Debug, Clone, Default)]
pub struct Row {
    /// The kit.
    pub kit: String,
    /// Its class.
    pub class: String,
    /// The biome it stood in.
    pub biome: String,
    /// The tier of its world.
    pub tier: u8,
    /// Whether its boss was killed.
    pub killed: bool,
    /// Whether its exit portal stood and was sent: a quest portal sent after its boss's death
    /// that takes a player elsewhere.
    pub exit: bool,
    /// Its quest portals sent, of those planned.
    pub quest: (usize, usize),
    /// Its teleporters sent, of those planned.
    pub teleporters: (usize, usize),
    /// Whether its boss room is sealed; `None` without a boss spot.
    pub sealed: Option<bool>,
    /// Whether a linked portal leads into it.
    pub linked: Option<bool>,
    /// Why a check failed, if one did.
    pub why: String,
}

impl Row {
    /// Whether it passes: its exit portal sent, and a sealed boss room a way in.
    #[must_use]
    pub fn passes(&self) -> bool {
        let way_in = self.sealed != Some(true) || self.linked == Some(true);
        self.exit && way_in && self.teleporters.0 == self.teleporters.1
    }

    fn tsv(&self) -> String {
        let yes = |b: bool| if b { "yes" } else { "no" };
        let maybe = |b: Option<bool>| b.map_or("-", yes);
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}/{}\t{}/{}\t{}\t{}\t{}\t{}",
            self.kit,
            self.class,
            self.biome,
            self.tier,
            yes(self.killed),
            yes(self.exit),
            self.quest.0,
            self.quest.1,
            self.teleporters.0,
            self.teleporters.1,
            maybe(self.sealed),
            maybe(self.linked),
            if self.passes() { "pass" } else { "FAIL" },
            self.why
        )
    }
}

/// The table's header ([`Row`]).
pub const HEADER: &str = "kit\tclass\tbiome\ttier\tboss killed\texit portal\tquest portals sent\t\
                          teleporters sent\tboss room sealed\tlinked portal in\tresult\twhy";

/// Runs the sweep (module docs); returns its rows, also written to `sweep.tsv` in the run's
/// folder.
///
/// # Errors
///
/// A folder, trvd or its admin socket failing; a kit's own failure is its row's.
pub async fn sweep(options: &Options) -> Result<Vec<Row>> {
    private_dir(&options.out, true)?;
    if std::fs::read_dir(&options.out)?.next().is_some() {
        bail!(
            "{} is not empty: a sweep makes its run's folder new",
            options.out.display()
        );
    }
    let planned = plan(options)?;
    println!("{} kits to sweep", planned.len());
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
        target: SocketAddr::from((SWEEP_ADDRESS, AS_PORT)),
        keys: keys.keys,
        version: keys.profile.version_check.value,
        account,
    };
    let mut rows = Vec::new();
    // Each tier's world once, its kits that fit in none of its hexes on to their next tier.
    let mut pending: BTreeMap<u8, Vec<Planned>> = BTreeMap::new();
    for kit in planned {
        pending.entry(tier_order(kit.tier())).or_default().push(kit);
    }
    while let Some((_, kits)) = pending.pop_first() {
        let tier = kits[0].tier();
        let names: Vec<String> = kits.iter().map(|kit| kit.kit.clone()).collect();
        match sweep_tier(&mut admin, &player, tier, kits).await {
            Ok((done, moved)) => {
                rows.extend(done);
                for kit in moved {
                    pending.entry(tier_order(kit.tier())).or_default().push(kit);
                }
            }
            Err(error) => {
                println!("tier {tier}: {error:#}");
                trvd.check()?;
                for kit in names {
                    rows.push(Row {
                        kit,
                        tier,
                        why: format!("sweep error in its tier's world: {error:#}"),
                        ..Row::default()
                    });
                }
            }
        }
    }
    trvd.stop();
    let mut table = format!("{HEADER}\n");
    for row in &rows {
        writeln!(table, "{}", row.tsv())?;
    }
    write_private(&options.out.join("sweep.tsv"), &table)?;
    print!("{table}");
    let passed = rows.iter().filter(|row| row.passes()).count();
    println!("{passed} of {} kits pass", rows.len());
    Ok(rows)
}

/// The kits of the draw, each with the biome and tier it goes to (module docs).
fn plan(options: &Options) -> Result<Vec<Planned>> {
    let limits = KitLimits::DEFAULT;
    let files = Arc::new(FilePieces::new(limits));
    let data = KitData::builtin();
    let live: Vec<String> = if options.events {
        data.events.keys().cloned().collect()
    } else {
        Vec::new()
    };
    let mut kits = Kits::none();
    if let Some(dir) = &options.dungeons {
        let (found, _) = load_kits(dir, &limits).with_context(|| dir.display().to_string())?;
        kits = Kits::new(found, Arc::clone(&files) as _, &live);
    }
    if let Some(root) = &options.archive {
        let (found, _) =
            load_archive(root, &data.kinds, &limits).with_context(|| root.display().to_string())?;
        kits = kits.join(Kits::archive(found, Arc::clone(&files) as _, &live));
    }
    if let Some(folder) = &options.lairs {
        let (found, _) =
            load_lairs(folder, &limits).with_context(|| folder.display().to_string())?;
        let mut lairs = Kits::lairs(found, Arc::clone(&files) as _, &live);
        if options.archive.is_some() {
            (lairs, _) = lairs.linked(&kits, &live);
        }
        kits = kits.join(lairs);
    }
    if kits.list().is_empty() {
        bail!("no kits: name --dungeons, --archive or --lairs");
    }
    // The biomes of each tier's world, its zones round the spawn.
    let tiers: Vec<(u8, Vec<Biome>)> = (0..=TIER_MAX)
        .filter_map(|tier| Some((tier, biomes_of(&tier_ground(tier).ok()?))))
        .collect();
    let mut planned = Vec::new();
    for (kit, draw) in kits.draws() {
        if draw.out.is_some()
            || !matches!(
                draw.class,
                KitClass::Large | KitClass::Lair | KitClass::Recipe
            )
        {
            continue;
        }
        if !options.only.is_empty() && !options.only.contains(&kit.name) {
            continue;
        }
        // The lowest tier above Novice that holds one of its biomes, else Novice.
        let mut places = Vec::new();
        for (tier, biomes) in &tiers {
            let held = draw.biomes.iter().filter(|biome| biomes.contains(biome));
            places.extend(held.map(|&biome| (*tier, biome)));
        }
        places.sort_by_key(|&(tier, _)| tier_order(tier));
        if places.is_empty() {
            println!(
                "{}: no tier's world holds its biomes {:?}",
                kit.name, draw.biomes
            );
            continue;
        }
        planned.push(Planned {
            kit: kit.name.clone(),
            class: draw.class,
            places,
            tried: Vec::new(),
        });
    }
    Ok(planned)
}

/// The seed of the world of `tier`.
fn tier_seed(tier: u8) -> u32 {
    0x0D60 + u32::from(tier)
}

/// The ground of the world of `tier`, as trvd makes it, without the install's template: its
/// layout and zones are the same.
fn tier_ground(tier: u8) -> Result<AdventureGround> {
    let level = ZoneLevel::new(tier).ok_or_else(|| anyhow!("no tier {tier}"))?;
    let made = TierWorld::new(level, tier_seed(tier));
    Ok(AdventureGround::new(made, ShellTemplate::blank())?)
}

/// The hexes round the spawn of `ground` within the map's rings, nearest first, each with its
/// zone's biome.
fn hexes_of(ground: &AdventureGround) -> Vec<(Hex, Biome)> {
    let spawn = ground.spawn_hex();
    let rings = (1..=MAP_RINGS).flat_map(|ring| spawn.ring(ring));
    let hexes = rings.filter_map(|hex| {
        let zone = ground.layout().zone_of(hex)?;
        Some((hex, ground.recipe().zones[zone].biome))
    });
    hexes.collect()
}

fn biomes_of(ground: &AdventureGround) -> Vec<Biome> {
    let mut biomes: Vec<Biome> = hexes_of(ground)
        .into_iter()
        .map(|(_, biome)| biome)
        .collect();
    biomes.sort_unstable();
    biomes.dedup();
    biomes
}

/// The sweep's player: where it logs in, with what, as which account.
struct Player {
    target: SocketAddr,
    keys: FramingKeys,
    version: String,
    account: libretrv_admin::AccountId,
}

/// The kits of `tier`'s world, in rounds of one kit a hex: placed while the world is empty, then
/// visited by the player. Returns their rows, and the kits that fit in none of its hexes whose
/// next place is another tier's.
async fn sweep_tier(
    admin: &mut AdminClient,
    player: &Player,
    tier: u8,
    mut kits: Vec<Planned>,
) -> Result<(Vec<Row>, Vec<Planned>)> {
    let world: WorldSummary = admin
        .call_as(&Request::WorldCreate(WorldCreateParams {
            name: None,
            kind: WorldKind::Adventure,
            seed: Some(u64::from(tier_seed(tier))),
            tier: Some(tier),
        }))
        .await
        .context("world.create")?;
    let ground = tier_ground(tier)?;
    let hexes = hexes_of(&ground);
    let (mut rows, mut moved) = (Vec::new(), Vec::new());
    while !kits.is_empty() {
        // One kit a hex of its biome, the rest for the next round; a kit tries each hex once.
        let mut free: Vec<(Hex, Biome)> = hexes.clone();
        let mut placed = Vec::new();
        let mut later = Vec::new();
        for mut kit in kits {
            let mut fitted = None;
            let mut why = String::new();
            loop {
                let untried =
                    |(hex, biome): &(Hex, Biome)| *biome == kit.biome() && !kit.tried.contains(hex);
                let Some(index) = free.iter().position(untried) else {
                    break;
                };
                let (hex, _) = free.remove(index);
                kit.tried.push(hex);
                match place(admin, &ground, world.id, &kit.kit, hex).await? {
                    Ok(done) => {
                        fitted = Some(done);
                        break;
                    }
                    Err(refusal) => why = refusal,
                }
            }
            if let Some(done) = fitted {
                placed.push((kit, done));
                continue;
            }
            let left = hexes
                .iter()
                .filter(|(hex, biome)| *biome == kit.biome() && !kit.tried.contains(hex));
            if left.count() > 0 {
                later.push(kit);
                continue;
            }
            // Every hex of this place refused it: its next place.
            if kit.places.len() == 1 {
                rows.push(kit.unplaced(&why));
                continue;
            }
            kit.places.remove(0);
            kit.tried.clear();
            if kit.tier() == tier {
                later.push(kit);
            } else {
                moved.push(kit);
            }
        }
        if !placed.is_empty() {
            rows.extend(visit(admin, player, world.id, tier, &placed).await?);
        }
        kits = later;
    }
    Ok((rows, moved))
}

/// Places `kit` in `hex` of `world` (`world.dungeon_place` at the hex's site), waiting while the
/// world is busy with the player leaving; its refusal, if trvd refuses it.
async fn place(
    admin: &mut AdminClient,
    ground: &AdventureGround,
    world: libretrv_admin::WorldId,
    kit: &str,
    hex: Hex,
) -> Result<std::result::Result<DungeonPlaced, String>> {
    let [x, z] = ground.layout().site(hex);
    let request = Request::WorldDungeonPlace(WorldDungeonPlaceParams {
        world: WorldRef::Id(world),
        kit: kit.to_owned(),
        at: Some([x.floor() as i32, z.floor() as i32]),
    });
    for _ in 0..30 {
        match admin.call_as::<DungeonPlaced>(&request).await {
            Ok(done) => return Ok(Ok(done)),
            Err(error) if error.to_string().contains("player(s); move them out") => {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Err(error) => return Ok(Err(error.to_string())),
        }
    }
    bail!("world {world} stayed busy for 30 s")
}

/// The player enters `world` and checks each of `placed` in turn (module docs); after a check
/// that failed it enters again, its session perhaps ended.
async fn visit(
    admin: &mut AdminClient,
    player: &Player,
    world: libretrv_admin::WorldId,
    tier: u8,
    placed: &[(Planned, DungeonPlaced)],
) -> Result<Vec<Row>> {
    let _: serde::de::IgnoredAny = admin
        .call_as(&Request::WorldAssign(WorldAssignParams {
            account: AccountRef::Id(player.account),
            world: Some(WorldRef::Id(world)),
        }))
        .await
        .context("world.assign")?;
    let (mut session, mut seen) = enter(player).await?;
    let mut rows = Vec::new();
    for (kit, done) in placed {
        let row = check(
            admin,
            &mut session,
            &mut seen,
            player.account,
            world,
            kit,
            done,
        )
        .await;
        let row = match row {
            Ok(row) => row,
            Err(error) => {
                session.close().await;
                (session, seen) = enter(player).await?;
                Row {
                    kit: kit.kit.clone(),
                    tier,
                    why: format!("sweep error: {error:#}"),
                    ..Row::default()
                }
            }
        };
        println!("{}", row.tsv());
        rows.push(row);
    }
    session.close().await;
    // Gone from the world before the next round's placing.
    tokio::time::sleep(Duration::from_secs(2)).await;
    Ok(rows)
}

/// The player logged in to its assigned world and its client's load told (its first movement
/// where it entered).
async fn enter(player: &Player) -> Result<(Session, Seen)> {
    let config = ClientConfig::new(TestIdentity::new(GLYPH)?, player.version.clone());
    let mut session =
        Session::connect(&player.target.to_string(), player.keys.clone(), config).await?;
    session.login().await.context("the player's login")?;
    let mut seen = Seen::default();
    let entered = session
        .own_position()
        .context("no position in the player's entry")?;
    let here = [entered.x, entered.y, entered.z];
    stay(
        &mut session,
        &mut seen,
        here,
        Duration::from_secs(1),
        |_| false,
    )
    .await?;
    Ok((session, seen))
}

/// The entities the player was sent, by id: their prefab and where they stood.
#[derive(Default)]
struct Seen {
    entities: HashMap<u64, (String, [f32; 3])>,
}

impl Seen {
    fn take(&mut self, event: &Event) {
        if let Event::EntitySpawned {
            entity_id: Some(id),
            asset_path: Some(path),
            position: Some(at),
            ..
        } = event
        {
            self.entities
                .insert(*id, (path.clone(), [at.x, at.y, at.z]));
        }
    }

    /// Whether an entity of `prefab` was sent standing at `at`.
    fn holds(&self, prefab: &str, at: [f32; 3]) -> bool {
        self.entities.values().any(|(path, place)| {
            path == prefab && (0..3).all(|axis| (place[axis] - at[axis]).abs() <= SAME_PLACE)
        })
    }

    /// The entity of `prefab` sent standing within `within` blocks of `at`, the nearest.
    fn near(&self, prefab: &str, at: [f32; 3], within: f32) -> Option<u64> {
        let away = |place: &[f32; 3]| {
            (0..3).fold(0.0f32, |far, axis| far.max((place[axis] - at[axis]).abs()))
        };
        let found = self.entities.iter().filter(|(_, (path, _))| path == prefab);
        let found = found.filter_map(|(&id, (_, place))| {
            let far = away(place);
            (far <= within).then_some((far, id))
        });
        found.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, id)| id)
    }

    /// Whether a mob (a prefab of `npc/`, as every one of data/mobs.yaml's) was sent standing within
    /// a block of `at`: not a teleporter or prop of a dungeon that stood there before it woke.
    fn mob_stands_at(&self, at: [f32; 3]) -> bool {
        self.entities.values().any(|(path, place)| {
            path.starts_with("npc/") && (0..3).all(|axis| (place[axis] - at[axis]).abs() <= 1.0)
        })
    }
}

/// The player's checks of one dungeon (module docs).
async fn check(
    admin: &mut AdminClient,
    session: &mut Session,
    seen: &mut Seen,
    account: libretrv_admin::AccountId,
    world: libretrv_admin::WorldId,
    kit: &Planned,
    done: &DungeonPlaced,
) -> Result<Row> {
    let portals = &done.portals;
    let mut row = Row {
        kit: kit.kit.clone(),
        class: format!("{:?}", kit.class).to_lowercase(),
        biome: done.dungeon.biome.clone(),
        tier: kit.tier(),
        sealed: portals.sealed,
        linked: portals.linked,
        ..Row::default()
    };
    let mut why: Vec<String> = Vec::new();
    let Some(boss) = done.dungeon.boss else {
        row.why = "no boss spot".to_owned();
        return Ok(row);
    };
    if portals.buried {
        why.push("its boss's spot lies buried in its blocks".to_owned());
    }
    let at = [boss[0] as f32 + 0.5, boss[1] as f32, boss[2] as f32 + 0.5];
    go(admin, session, seen, account, world, at).await?;
    let woke = stay(session, seen, at, WAKE, |seen| seen.mob_stands_at(at)).await?;
    if !woke {
        why.push("its boss was not sent".to_owned());
    }
    let killed: MobKillReport = admin
        .call_as(&Request::MobKill(MobKillParams {
            account: AccountRef::Id(account),
            reach: Some(KILL_REACH),
            bosses: true,
        }))
        .await
        .context("mob.kill")?;
    row.killed = killed.killed.iter().any(|mob| mob.boss);
    if !row.killed {
        why.push("no boss to kill".to_owned());
    }
    let sent = |seen: &Seen, portals: &[PlannedPortal]| {
        portals
            .iter()
            .filter(|p| seen.holds(&p.prefab, p.at))
            .count()
    };
    let quest = &portals.quest;
    stay(session, seen, at, CLEAR, |seen| {
        sent(seen, quest) == quest.len()
    })
    .await?;
    // Those not sent yet, where they stand: a column the player now holds brings them.
    for portal in portals.quest.iter().chain(&portals.teleporters) {
        if !seen.holds(&portal.prefab, portal.at) {
            go(admin, session, seen, account, world, portal.at).await?;
            let (prefab, place) = (portal.prefab.clone(), portal.at);
            stay(session, seen, portal.at, LATE, |seen| {
                seen.holds(&prefab, place)
            })
            .await?;
        }
    }
    row.quest = (sent(seen, quest), quest.len());
    row.teleporters = (sent(seen, &portals.teleporters), portals.teleporters.len());
    // An exit: a quest portal in the boss's room that takes a player to another portal's place,
    // which a walk from the open air meets (DungeonReach::exits).
    let out = |p: &PlannedPortal| {
        p.by_boss && p.to != p.at && quest.iter().any(|q| q.at == p.to && q.open)
    };
    row.exit = row.killed && quest.iter().any(|p| out(p) && seen.holds(&p.prefab, p.at));
    if quest.is_empty() {
        why.push("its plan stands no quest portal".to_owned());
    } else if quest.iter().all(|p| p.to == p.at) {
        why.push("its one quest portal leads to itself".to_owned());
    } else if !quest.iter().any(|p| p.by_boss) {
        why.push("no quest portal in its boss room".to_owned());
    } else if !quest.iter().any(out) {
        why.push("its boss room's quest portals lead only within it".to_owned());
    } else if row.quest.0 < row.quest.1 {
        why.push(format!(
            "{} quest portals not sent",
            row.quest.1 - row.quest.0
        ));
    }
    if row.teleporters.0 < row.teleporters.1 {
        why.push(format!(
            "{} teleporters not sent",
            row.teleporters.1 - row.teleporters.0
        ));
    }
    if row.sealed == Some(true) && row.linked != Some(true) {
        why.push("sealed boss room, no linked portal in".to_owned());
    }
    row.why = why.join("; ");
    Ok(row)
}

/// The player moved to `at` (`world.tp`) and standing there.
async fn go(
    admin: &mut AdminClient,
    session: &mut Session,
    seen: &mut Seen,
    account: libretrv_admin::AccountId,
    world: libretrv_admin::WorldId,
    at: [f32; 3],
) -> Result<()> {
    let _: serde::de::IgnoredAny = admin
        .call_as(&Request::WorldTp(WorldTpParams {
            account: AccountRef::Id(account),
            world: WorldRef::Id(world),
            position: Some(at),
        }))
        .await
        .context("world.tp")?;
    stay(session, seen, at, Duration::from_millis(400), |_| false).await?;
    Ok(())
}

/// The player stands at `at` for up to `time`, sending its movement there as the real client does
/// and taking what it is sent, until `done` holds; whether it did.
async fn stay(
    session: &mut Session,
    seen: &mut Seen,
    at: [f32; 3],
    time: Duration,
    done: impl Fn(&Seen) -> bool,
) -> Result<bool> {
    let until = Instant::now() + time;
    let step = Movement {
        position: Vec3::new(at[0], at[1], at[2]),
        velocity: Vec3::new(0.0, 0.0, 0.0),
    };
    loop {
        if done(seen) {
            return Ok(true);
        }
        let now = Instant::now();
        if now >= until {
            return Ok(false);
        }
        session.send_movement(&step).await?;
        let tick = now + libretrv_client::choices::MOVEMENT_INTERVAL;
        while Instant::now() < tick.min(until) {
            let left = tick.min(until) - Instant::now();
            match session.poll_event_for(left).await? {
                Some(event) => seen.take(&event),
                None => break,
            }
        }
    }
}

/// Allows the sweep's player's account and skips its import.
async fn allow(admin: &mut AdminClient) -> Result<libretrv_admin::AccountId> {
    let account: AccountSummary = admin
        .call_as(&Request::AccountAllow(AccountAllowParams {
            glyph_account_id: GlyphAccountId::new(GLYPH.to_string())?,
            display_name: Some(DisplayName::new("sweep")?),
        }))
        .await
        .context("account.allow")?;
    let _: serde::de::IgnoredAny = admin
        .call_as(&Request::ImportSkip(ImportSkipParams {
            account: AccountRef::Id(account.id),
            confirm: true,
        }))
        .await
        .context("import.skip")?;
    Ok(account.id)
}

/// The sweep's trvd: its process, folder and admin socket.
struct Trvd {
    child: Child,
    socket: PathBuf,
}

impl Trvd {
    /// Writes the run's trvd.yaml and hub entry and starts trvd at the lowest priority, its log
    /// in trvd.log.
    fn start(options: &Options) -> Result<Self> {
        let out = &options.out;
        for dir in ["entry", "secrets", "tmp"] {
            private_dir(&out.join(dir), false)?;
        }
        write_private(
            &out.join("entry/hub.world-shared.jsonl"),
            &synthetic_entry()?,
        )?;
        write_private(&out.join("trvd.yaml"), &trvd_yaml(options)?)?;
        let log = std::fs::File::create(out.join("trvd.log"))?;
        let child = Command::new("nice")
            .args(["-n", "19"])
            .arg(&options.trvd)
            .arg("--config")
            .arg(out.join("trvd.yaml"))
            .current_dir(out)
            .env("TMPDIR", out.join("tmp"))
            .env("SQLITE_TMPDIR", out.join("tmp"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .with_context(|| format!("starting {}", options.trvd.display()))?;
        Ok(Self {
            child,
            socket: out.join("admin.sock"),
        })
    }

    /// Its admin socket once it answers.
    async fn ready(&mut self) -> Result<AdminClient> {
        let began = Instant::now();
        loop {
            self.check()?;
            if let Ok(client) = AdminClient::connect(&self.socket).await {
                return Ok(client);
            }
            if began.elapsed() > START {
                bail!("trvd did not come up in {START:?}");
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// An error once trvd has stopped.
    fn check(&mut self) -> Result<()> {
        match self.child.try_wait()? {
            Some(status) => bail!("trvd stopped: {status}; see trvd.log"),
            None => Ok(()),
        }
    }

    /// Stops it, the process this sweep started: SIGTERM, then a kill after 20 s.
    fn stop(&mut self) {
        let pid = self.child.id().to_string();
        let _ = Command::new("kill").args(["-TERM", &pid]).status();
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(20) {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Trvd {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            self.stop();
        }
    }
}

/// The run's trvd.yaml: [`SWEEP_ADDRESS`] only, the kits' folders, every event live with
/// `events`, no world expiring, a hit to 0 a knockout, info logs as JSON lines with the
/// dungeons' debug lines.
fn trvd_yaml(options: &Options) -> Result<String> {
    let quoted = |path: &Path| -> Result<String> {
        let found = path
            .canonicalize()
            .with_context(|| format!("no {}", path.display()))?;
        let text = found
            .to_str()
            .with_context(|| format!("{} is not UTF-8", found.display()))?;
        Ok(serde_json::to_string(text)?)
    };
    let out = &options.out;
    let install = quoted(&options.install)?;
    let profiles = quoted(&options.protocol.join("profiles"))?;
    let schemas = quoted(&options.protocol.join("schemas"))?;
    let entry = quoted(&out.join("entry/hub.world-shared.jsonl"))?;
    let secrets = quoted(&out.join("secrets"))?;
    let db = serde_json::to_string(
        &out.join("trvd.db")
            .canonicalize()
            .unwrap_or(out.join("trvd.db")),
    )?;
    let socket = serde_json::to_string(&out.canonicalize()?.join("admin.sock"))?;
    let mut kits = String::new();
    for (key, folder) in [
        ("dungeons", &options.dungeons),
        ("dungeon_archive", &options.archive),
        ("lairs", &options.lairs),
    ] {
        if let Some(folder) = folder {
            writeln!(kits, "  {key}: {}", quoted(folder)?)?;
        }
    }
    if options.events {
        let events: Vec<&String> = KitData::builtin().events.keys().collect();
        writeln!(kits, "  live_events: {}", serde_json::to_string(&events)?)?;
    }
    Ok(format!(
        r#"install: {{path: {install}}}
listen: {{as: ["{SWEEP_ADDRESS}:{AS_PORT}"], world: ["{SWEEP_ADDRESS}"]}}
world:
  port_base: {WORLD_PORT_BASE}
  public_world_address: "{SWEEP_ADDRESS}"
  lifetime: 0
  idle_stop: 0
  content: install
  entry_content: {entry}
  map_stream: false
  player_death: "off"
{kits}store: {{db_path: {db}}}
admin: {{socket: {socket}, group: null, chat_accounts: []}}
protocol: {{profiles_dir: {profiles}, schemas_dir: {schemas}, secrets_dir: {secrets}}}
access: {{allowed_cidrs: [127.0.0.0/8]}}
logging: {{level: "info,libretrv_world::instance=debug,libretrv_world::adventure::dungeons=debug", format: json}}
"#
    ))
}
