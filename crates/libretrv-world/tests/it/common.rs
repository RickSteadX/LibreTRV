//! Shared fixtures: content shaped like build 103-455, stores, accounts and event helpers.
//!
//! Glyph account ids here are obviously fake (`test-glyph-0001`); no real ticket, email or account
//! id appears anywhere in these tests.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{BlockPalette, ClassInfo, DamageInfo, PaletteEntry, Prefabs};
use libretrv_store::{AccountId, Actor, Store, WorldId, WorldKind};
use libretrv_world::{
    Block, BlockCatalog, BlockId, BlockPos, ClassCatalog, ColumnTerrain, CornerstonePlacement,
    EditApplied, EntityId, EntityIds, FlatWorlds, Instance, Outgoing, PlayerSeed, PlotSpec,
    Registry, RegistryOptions, SessionId, WorldContent, WorldError, WorldEvent, WorldFactory,
    WorldSpec,
};

/// The 20 class file stems of build 103-455 (docs/research/s6-content-census.md §4).
pub const CLASS_STEMS: [&str; 20] = [
    "adventurer",
    "bard",
    "candybarbarian",
    "chloromancer",
    "crimefighter",
    "dinotamer",
    "dinotamer_ultimate",
    "dracolyte",
    "dracolyte_ultimate",
    "faetrickster",
    "gunslinger",
    "icemage",
    "knight",
    "lunarlancer",
    "neonninja",
    "piratelord",
    "shadowhunter",
    "solarion",
    "spirittank",
    "tombraiser",
];

/// Fixture palette paths, in palette order.
pub const PALETTE_PATHS: [&str; 8] = [
    "placeable/block/color/blue_01",
    "placeable/block/color/red_01",
    "placeable/block/glass/black_01",
    "placeable/block/textured/stone_01",
    "placeable/block/textured/grass_01",
    "placeable/block/metal/iron_01",
    "placeable/sign/player/sign_01",
    "placeable/mechanical/door_01",
];

/// The plaza block FlatWorlds picks (first `color/` entry).
pub const BLUE: Block = Block::Palette(BlockId(0));
pub const RED: Block = Block::Palette(BlockId(1));
pub const GLASS: Block = Block::Palette(BlockId(2));
/// The ground block FlatWorlds picks (first `textured/` entry).
pub const STONE: Block = Block::Palette(BlockId(3));
/// A block id the fixture palette does not have.
pub const UNKNOWN: Block = Block::Palette(BlockId(8));

/// Top layer of the flat ground in the layout these tests use ([`flat_worlds`]): the hub's and the
/// adventure worlds' alike.
pub const SURFACE: i32 = libretrv_world::provisional::FLAT_SURFACE_Y;

/// The hub's protected centre in the layout these tests use: the plaza around the origin.
pub const HUB_CENTRE: ([i32; 3], [i32; 3]) = ([-16, 0, -16], [16, 255, 16]);

/// The default factory with the hub's plaza, spawn and protected centre moved around the origin,
/// on ground whose top layer is [`SURFACE`]. The real default sits at the official hub's spawn
/// (checked in `hub_layout`); nothing tested here depends on where the plaza is.
pub fn flat_worlds(blocks: &BlockCatalog) -> FlatWorlds {
    let mut worlds = FlatWorlds::new(blocks).unwrap();
    worlds.hub.terrain.centre = [0, 0];
    worlds.hub.terrain.surface_y = SURFACE;
    let (min, max) = HUB_CENTRE;
    worlds.hub.initial_protection[0].bounds = libretrv_store::Aabb::from_corners(min, max);
    worlds
}

/// [`flat_worlds`] whose hub stands on `terrain`.
pub fn hub_on(blocks: &BlockCatalog, terrain: ColumnTerrain) -> Box<dyn WorldFactory> {
    let flat = flat_worlds(blocks);
    Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Hub {
            setup.generator = Box::new(terrain.clone());
        }
        Ok(setup)
    })
}

/// Longer than any claim's reply on the built-in timing: the tallest build's 150 layer steps,
/// then 16 chunks relit.
pub const RAISED: Duration = Duration::from_secs(25);

/// A claim's time, [`RAISED`] ago, and now: a claim then has risen at a tick now, and the clock
/// of later calls runs on from there.
pub fn claimed_and_risen() -> (Instant, Instant) {
    let now = Instant::now();
    let claimed = now.checked_sub(RAISED);
    (
        claimed.expect("the clock runs longer than a claim's reply"),
        now,
    )
}

/// The lots of the hub's plots in [`plotted_worlds`]: east and west on the ground, and high, its
/// floor 60, so its band starts above the ground's bottom.
pub const EAST: [i32; 2] = [48, 48];
pub const WEST: [i32; 2] = [-112, -112];
pub const HIGH: [i32; 2] = [-64, -112];
/// The lots of the adventure worlds' plots in [`plotted_worlds`], on the ground: one facing 0, one
/// facing 1.
pub const FAR: [i32; 2] = [496, 496];
pub const TURNED: [i32; 2] = [-512, -512];

/// [`flat_worlds`] with plots ([`EAST`] and the others).
pub fn plotted_worlds(blocks: &BlockCatalog) -> FlatWorlds {
    let mut worlds = flat_worlds(blocks);
    let plot = |origin, floor, facing| PlotSpec {
        origin,
        floor,
        facing,
    };
    let floor = SURFACE + 1;
    worlds.hub.config.plots = vec![
        plot(EAST, floor, 0),
        plot(WEST, floor, 0),
        plot(HIGH, 60, 0),
    ];
    worlds.adventure.config.plots = vec![plot(FAR, floor, 0), plot(TURNED, floor, 1)];
    worlds
}

/// The id of the plot whose lot is the column at `origin` in `instance`.
pub fn plot_at(instance: &Instance, origin: [i32; 2]) -> EntityId {
    let mut plots = instance.plots();
    plots
        .find(|plot| plot.spec.origin == origin)
        .expect("a plot")
        .id
}

/// A hit of `flat`, every other field at its default.
pub fn flat_hit(flat: i64) -> DamageInfo {
    DamageInfo {
        flat,
        ..DamageInfo::DEFAULT
    }
}

pub fn admin() -> Actor {
    Actor::Admin {
        uid: 1000,
        pid: 4242,
    }
}

pub fn server() -> Actor {
    Actor::Server { pid: 77 }
}

pub fn palette() -> BlockPalette {
    BlockPalette {
        entries: PALETTE_PATHS
            .iter()
            .enumerate()
            .map(|(index, path)| PaletteEntry {
                index: index as u32,
                path: (*path).to_owned(),
                block_type: None,
                flags: None,
                value: None,
                raw: [Some(index as u64 * 2), Some(0), Some(index as u64)],
            })
            .collect(),
    }
}

pub fn class_table() -> Vec<ClassInfo> {
    CLASS_STEMS
        .iter()
        .map(|stem| ClassInfo {
            id: (*stem).to_owned(),
            display_key: None,
            display_name: Some(format!("Class {stem}")),
            is_variant: stem.ends_with("_ultimate"),
        })
        .collect()
}

/// The fixture content: the palette, the classes and the firefly's bullet.
pub fn content() -> Arc<WorldContent> {
    let bullet = libretrv_world::mobs::firefly_bullet();
    Arc::new(
        WorldContent::new(
            BlockCatalog::from_palette(&palette()).unwrap(),
            ClassCatalog::from_classes(&class_table()).unwrap(),
        )
        .with_prefabs(Prefabs::from_prefabs([bullet])),
    )
}

pub fn options() -> RegistryOptions {
    RegistryOptions {
        server: server(),
        hub_name: "hub".into(),
        starter_class: None,
        world_seed: 0,
        world_lifetime: None,
    }
}

/// [`Registry::tier_world`] with the tier's fixed seed ([`TierWorld::seed_for`] of 0), so a
/// test's ground is the same every run.
pub trait FixedTierWorld {
    fn fixed_tier_world(
        &mut self,
        store: &mut Store,
        tier: libretrv_world::worlds::ZoneLevel,
    ) -> Result<WorldId, WorldError>;
}

impl FixedTierWorld for Registry {
    fn fixed_tier_world(
        &mut self,
        store: &mut Store,
        tier: libretrv_world::worlds::ZoneLevel,
    ) -> Result<WorldId, WorldError> {
        let seed = libretrv_world::worlds::TierWorld::seed_for(0, tier);
        self.tier_world(store, tier, 0, seed)
    }
}

/// A fresh counter of entity ids, from the first one the registry hands out.
pub fn ids() -> EntityIds {
    EntityIds::new(libretrv_world::provisional::FIRST_ENTITY_ID)
}

/// A store, a registry with the hub loaded, and helpers.
pub struct Harness {
    pub store: Store,
    pub registry: Registry,
    pub hub: WorldId,
    next_glyph: u32,
}

impl Harness {
    /// In-memory store, default flat worlds.
    pub fn new() -> Self {
        Self::with_store(Store::open_in_memory().unwrap())
    }

    pub fn with_store(store: Store) -> Self {
        let content = content();
        let factory = flat_worlds(&content.blocks);
        Self::with_factory(store, content, Box::new(factory))
    }

    /// In-memory store, [`plotted_worlds`].
    pub fn plotted() -> Self {
        Self::with_plots(Store::open_in_memory().unwrap())
    }

    pub fn with_plots(store: Store) -> Self {
        let content = content();
        let factory = plotted_worlds(&content.blocks);
        Self::with_factory(store, content, Box::new(factory))
    }

    pub fn with_factory(
        store: Store,
        content: Arc<WorldContent>,
        factory: Box<dyn WorldFactory>,
    ) -> Self {
        Self::with_options(store, content, factory, options())
    }

    pub fn with_options(
        mut store: Store,
        content: Arc<WorldContent>,
        factory: Box<dyn WorldFactory>,
        options: RegistryOptions,
    ) -> Self {
        let mut registry = Registry::new(content, factory, options, ids());
        let hub = registry.ensure_hub(&mut store).unwrap();
        let next_glyph = store.accounts().list().unwrap().len() as u32 + 1;
        Self {
            store,
            registry,
            hub,
            next_glyph,
        }
    }

    /// Allow-lists a new account with an obviously fake Glyph id.
    pub fn account(&mut self, name: &str) -> AccountId {
        let glyph = format!("test-glyph-{:04}", self.next_glyph);
        self.next_glyph += 1;
        self.store
            .accounts()
            .allow(admin(), &glyph, Some(name))
            .unwrap()
            .id
    }

    pub fn join(&mut self, session: u64, account: AccountId) -> Vec<Outgoing> {
        self.registry
            .join_hub(
                &mut self.store,
                SessionId(session),
                PlayerSeed::new(account),
            )
            .unwrap()
    }

    pub fn edit(
        &mut self,
        session: u64,
        pos: BlockPos,
        block: Block,
    ) -> Result<EditApplied, WorldError> {
        self.registry.edit_block(SessionId(session), pos, block)
    }

    /// `session`'s claim of the plot at `origin` in its world, its build risen and the plot ready
    /// before this returns (the tick's events are dropped).
    pub fn place(
        &mut self,
        session: u64,
        origin: [i32; 2],
    ) -> Result<CornerstonePlacement, WorldError> {
        let world = self.registry.world_of(SessionId(session)).unwrap();
        let plot = plot_at(self.instance(world), origin);
        let (claimed, now) = claimed_and_risen();
        let placed =
            self.registry
                .claim_plot(&mut self.store, SessionId(session), plot, claimed)?;
        self.registry.tick(now);
        Ok(placed)
    }

    pub fn hub(&self) -> &Instance {
        self.registry.instance(self.hub).unwrap()
    }

    pub fn instance(&self, world: WorldId) -> &Instance {
        self.registry.instance(world).unwrap()
    }
}

/// The events addressed to `session`, in order.
pub fn to(events: &[Outgoing], session: u64) -> Vec<WorldEvent> {
    events
        .iter()
        .filter(|outgoing| outgoing.to == SessionId(session))
        .map(|outgoing| outgoing.event.clone())
        .collect()
}

/// Every session addressed.
pub fn recipients(events: &[Outgoing]) -> BTreeSet<u64> {
    events.iter().map(|outgoing| outgoing.to.0).collect()
}

/// The entity id in the `Joined` event addressed to `session`.
pub fn joined_entity(events: &[Outgoing], session: u64) -> EntityId {
    to(events, session)
        .into_iter()
        .find_map(|event| match event {
            WorldEvent::Joined { entity, .. } => Some(entity),
            _ => None,
        })
        .expect("a Joined event")
}

/// The user's install, or `None` (after a note on stderr) when it is absent. Found through
/// `TRV_INSTALL`, else `<workspace>/Trove/Games/Trove/Live`; only read.
pub fn install_root() -> Option<PathBuf> {
    let root = match std::env::var_os("TRV_INSTALL") {
        Some(root) => PathBuf::from(root),
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)?
            .join("Trove/Games/Trove/Live"),
    };
    if root.join("manifest.txt").is_file() {
        Some(root)
    } else {
        eprintln!(
            "no TRV install at {}: skipping the install-backed part",
            root.display()
        );
        None
    }
}

/// The built-in data's tuning (data/tuning.yaml).
pub fn tuning() -> &'static libretrv_world::data::Tuning {
    libretrv_world::data::Data::builtin().tuning()
}

/// The content of `install` with crowding off for the zone spawns' mobs of `prefab`, so that a
/// test watches each one alone.
pub fn uncrowded(install: &libretrv_content::Install, prefab: &str) -> Arc<WorldContent> {
    let mut content = WorldContent::from_install(install, "en").unwrap();
    let kind = content.data.by_prefab(prefab).unwrap();
    let kind = content.mob_kinds.get_mut(&kind).unwrap();
    let mut prefab = (*kind.prefab).clone();
    prefab.crowds = false;
    kind.prefab = Arc::new(prefab);
    Arc::new(content)
}

/// How long [`mob`]'s mobs stand after their birth: the tests' timings hold them still for their
/// first ticks, where the data's wake (40 ms, OBSERVED) would set them moving.
pub const MOB_WAKE: std::time::Duration = std::time::Duration::from_millis(250);

/// A mob of `kind` born with `health`, of the built-in data, standing [`MOB_WAKE`].
pub fn mob(kind: &str, health: f64) -> libretrv_world::MobSeed {
    let seed = libretrv_world::MobSeed::new(kind, libretrv_world::data::Data::builtin(), health);
    seed.waking_after(MOB_WAKE)
}

/// The firefly's attack: its shot from the data, its prefabs' numbers.
pub fn firefly_attack() -> libretrv_world::Ranged {
    let firefly = libretrv_world::data::Data::builtin()
        .named("firefly")
        .unwrap();
    let basic = libretrv_world::ShooterBasic::FIREFLY;
    let shooter = libretrv_world::mobs::firefly_shooter();
    let shot = firefly.shot.as_ref().unwrap();
    libretrv_world::Ranged::of(&firefly.ability, shot, &basic, &shooter).unwrap()
}
