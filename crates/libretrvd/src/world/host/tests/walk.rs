//! The quest framework's walk (C5, target/agents/notes/quests2/plan.md): a new account, with the
//! tutorial on, walks the golden thread on the install's content (`TRV_INSTALL`), the archive's
//! pads (`TRV_DUNGEON_ARCHIVE`) and a captured hub (`TRV_PRIVATE_ENTRY`), from its starter class
//! to `golden_thread_23_interact`, then the first step of each thread 22 opens. Each step is met
//! the way a client's request or the world's tick meets it, on the objects and NPCs the worlds
//! stand; the client is a model of its 0x23A reader (`protocol::objectives::reader`) fed the entry
//! body and every delta after it, and after each step it holds the next step whole in f6 and
//! tracks it in f9. Mid-thread the player relogs and changes worlds with its progress kept, and
//! the experience step 22's completion pays levels it into the gems thread's `classlevel` step
//! that 22 opens, which completes in the same change.
//!
//! What the fixture cannot run whole goes through the host's own entry for the world's event,
//! never a made-up objective event: a dungeon's end is the world's `QuestCompleted`
//! (`world_quests_done`), a harvest's or a mine's loot the registry's `credit_loot`, a dungeon
//! drop an admin's grant (no play).

use std::path::Path;

use libretrv_content::dungeon::KitLimits;
use libretrv_content::tables::collection_type::EQUIPMENT_APPEARANCE;
use libretrv_content::tables::lockbox_rule;
use libretrv_world::ItemStack;
use libretrv_world::adventure::shrines::ShrinePads;
use libretrv_world::delves::{DelveData, DelveOrder};
use libretrv_world::dungeon_runs::ChestRole;
use libretrv_world::golden_thread::ThreadData;
use libretrv_world::progress::Progress;
use libretrv_world::worlds::ZoneLevel;

use super::*;
use crate::protocol::objectives::OBJECTIVES_COMPONENT;
use crate::protocol::objectives::reader::Model;
use crate::world::content::{
    CapturedEntryContent, Catalog, PlayerBuilder, StoreData, spawn_components, spawn_prefab,
};

const S: SessionId = SessionId(1);
/// The ring's slot type (FACT, the golden thread's step 19 `equipped` names it).
const RING: i64 = 6;
const OWN: u64 = 41;
const ADMIN: Actor = Actor::Admin { uid: 1, pid: 1 };

/// The install, the archive and the captured hub entry, or `None` without them.
fn real() -> Option<(
    Arc<libretrv_world::WorldContent>,
    AdventureGrounds,
    Arc<HubEntry>,
)> {
    let root = std::path::PathBuf::from(std::env::var_os("TRV_INSTALL")?);
    let archive = std::env::var_os("TRV_DUNGEON_ARCHIVE")?;
    let entry = std::env::var_os("TRV_PRIVATE_ENTRY")?;
    if !root.join("manifest.txt").is_file() {
        return None;
    }
    let content = tables::from_install(&root).expect("the content loads");
    let data = &libretrv_world::data::KitData::builtin().spawn_shrines;
    let (pads, failed) = ShrinePads::load(Path::new(&archive), data, &KitLimits::DEFAULT);
    assert!(failed.is_empty(), "{failed:?}");
    let grounds = AdventureGrounds {
        shrines: Some(Arc::new(pads)),
        ..AdventureGrounds::blank()
    };
    // The hub as trvd serves it (`startup`, `server`): the captured entry, its players built from
    // the install, the golden thread's hub NPCs it lacks.
    let file = CapturedEntryContent::load(Path::new(&entry)).expect("the entry loads");
    let install = libretrv_content::Install::open(&root).expect("the install opens");
    let stats = crate::world::content::BaseStats::of(Data::builtin());
    let players = PlayerBuilder::load(&install, stats).expect("the players load");
    let players = players.with_world(&content);
    let hub = HubEntry::new(&file, Arc::new(players), Some(0)).expect("the entry builds");
    let (hub, _) = hub.with_npcs(
        &ThreadData::builtin().hub_npcs,
        crate::world::content::as_placed,
    );
    let fourth = "npc/hub/qubesly_scriptable_04";
    let fourth = hub
        .spawn_burst()
        .find(|spawn| spawn_prefab(spawn).as_deref() == Some(fourth));
    let carried = fourth.map(|spawn| spawn_components(spawn).len());
    assert!(
        carried > Some(2),
        "Qubesly 04 spawns without Qubesly 03's state: {carried:?}"
    );
    Some((content, grounds, Arc::new(hub)))
}

/// What the player's client knows of its 0x23A: the reader model of its last entry's body and
/// of every delta since, in order, and the step f9 last named.
struct Client {
    model: Model,
    tracked: String,
}

impl Client {
    /// The client of an entry whose body is `body`, read whole.
    fn entered(body: &[u8]) -> Self {
        let mut model = Model::new();
        let read = model
            .read(body)
            .unwrap_or_else(|why| panic!("the entry body: {why}"));
        Self {
            model,
            tracked: read.tracked().unwrap_or_default(),
        }
    }

    /// Reads each 0x23A delta to the own entity among `frames`, whole.
    fn told(&mut self, frames: &[RawMessage]) {
        for delta in deltas(frames, OWN, OBJECTIVES_COMPONENT) {
            let read = (self.model.read(&delta)).unwrap_or_else(|why| panic!("a delta: {why}"));
            if let Some(tracked) = read.tracked() {
                self.tracked = tracked;
            }
        }
    }
}

/// The walk: the fixture, its player's account, its outbox and its client.
struct Walk {
    f: Fixture,
    account: AccountId,
    to: OutboxReader,
    client: Client,
    /// The worlds made, by name.
    worlds: BTreeMap<&'static str, WorldId>,
}

impl Walk {
    /// `session`'s record.
    fn record(&self) -> &libretrv_world::adventures::Adventurer {
        self.f.host.quest_record(S).expect("a record")
    }

    /// The player enters `world` as a client does: its join, the entry built with its record's
    /// body after it, then its first move (`client_loaded`); the client starts again from that
    /// body.
    fn enter(&mut self, world: &'static str) {
        if self.f.host.members.contains_key(&S) {
            self.f.host.leave(&mut self.f.store, S);
        }
        self.f.hub = self.worlds[world];
        let (to, _) = self.f.join_unloaded(1, self.account, OWN, Seat::Client);
        self.to = to;
        // What went before the entry is no 0x23A the client holds yet.
        drain(&mut self.to);
        let body = self.f.host.objectives_shown(S).expect("a body");
        self.client = Client::entered(&body);
        self.f.host.client_loaded(&mut self.f.store, S);
        self.tick();
    }

    /// The host's tick: the bags' reports, the acts and the completions, then what the client was
    /// sent, read.
    fn tick(&mut self) {
        self.tick_at(Instant::now());
    }

    /// [`Walk::tick`] at `now`.
    fn tick_at(&mut self, now: Instant) {
        // The map-data connection's frames, taken as a client takes them.
        if let Some(map) = self.f.maps.get_mut(&1) {
            drain_frames(map);
        }
        let frames = drain(&mut self.to);
        self.client.told(&frames);
        self.f.host.think(&mut self.f.store, now);
        let frames = drain(&mut self.to);
        self.client.told(&frames);
    }

    /// `step` is the held golden step: in the record, tracked; in the client's f6, tracked in f9;
    /// and in a whole body an entry would carry now.
    fn holds(&self, step: &str) {
        let record = self.record();
        let held: Vec<&str> = record
            .held
            .iter()
            .filter(|h| !h.done)
            .map(|h| h.id.as_str())
            .collect();
        assert!(held.contains(&step), "{step} not held: {held:?}");
        assert_eq!(record.tracked, step, "the record tracks another");
        assert!(
            self.client.model.held().contains(&step),
            "{step} not in the client's f6: {:?}",
            self.client.model.held()
        );
        assert_eq!(self.client.tracked, step, "the client's f9");
        let body = self.f.host.objectives_shown(S).unwrap();
        let read = Model::new()
            .read(&body)
            .unwrap_or_else(|why| panic!("a body at {step}: {why}"));
        let f6: Vec<&str> = read.entries(6).iter().map(|e| e.key.as_str()).collect();
        assert!(f6.contains(&step), "{step} not in an entry's f6");
        assert_eq!(read.tracked().as_deref(), Some(step), "an entry's f9");
    }

    /// The entity of the object of `path` nearest the spawn in the player's world, the player
    /// moved beside it first; else of an entry spawn of `path` (the hub's NPCs and stations), the
    /// player moved beside a station.
    fn entity_of(&mut self, path: &str) -> i64 {
        let world = self.f.hub;
        let find = |f: &Fixture| {
            let instance = f.host.registry().instance(world).unwrap();
            let spawn = instance.spawn();
            let mut found: Vec<_> = (instance.objects())
                .filter(|object| object.path == path)
                .map(|object| (object.entity, object.cell))
                .collect();
            let far = |cell: &libretrv_world::BlockPos| {
                let (dx, dz) = (cell.x as f32 - spawn.x, cell.z as f32 - spawn.z);
                dx.hypot(dz)
            };
            found.sort_by(|a, b| far(&a.1).total_cmp(&far(&b.1)));
            found.first().copied()
        };
        if let Some((_, cell)) = find(&self.f) {
            // The player walks there, as a client does before it begins.
            let at = [
                cell.x as f32 + 1.5,
                cell.y as f32 + 1.0,
                cell.z as f32 + 1.5,
            ];
            // Its columns are streamed at the client's movement updates, as the ground pool
            // makes them.
            for _ in 0..400 {
                self.f.moved(1, at);
                self.tick();
                if let Some((Some(entity), _)) = find(&self.f) {
                    return i64::try_from(entity.0).unwrap();
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("{path} at {cell:?} is not shown beside it");
        }
        let entity = (self.f.host.entry.spawn_burst())
            .find(|spawn| spawn_prefab(spawn).as_deref() == Some(path))
            .and_then(|spawn| spawn.entity_id)
            .unwrap_or_else(|| panic!("{path} stands nowhere here"));
        let entity = i64::try_from(entity).unwrap();
        // A station the player walks to, as a craft's reach asks.
        if let Some((at, _)) = self.f.host.station_at(S, entity) {
            self.f.moved(1, [at.x + 1.0, at.y, at.z + 1.0]);
            self.tick();
        }
        entity
    }

    /// The player's interaction with an entity of `path`: its begin, then the tick. Whether
    /// the host cancelled the begin.
    fn interact(&mut self, path: &str) -> bool {
        let subject = self.entity_of(path);
        // The client hides a gated NPC or object whose gate its player fails, and refuses its
        // interaction (FACT 0x1DE, 0x316): what the step asks for must be shown.
        let sees = self.f.host.decide_gates(S, &[(path, None)]);
        assert_ne!(sees[0], Some(false), "{path} is hidden from the player");
        let frames = drain(&mut self.to);
        self.client.told(&frames);
        self.f
            .host
            .world_interaction(&mut self.f.store, S, subject, 1);
        let frames = drain(&mut self.to);
        let cancelled = names(&frames)
            .iter()
            .any(|name| name == "CancelInteractionRPC");
        self.client.told(&frames);
        self.tick();
        cancelled
    }

    /// `items` of a broken block reach the player's bag, as a harvest's or a mine's do.
    fn mined(&mut self, items: &[(&str, u32)]) {
        let stacks = items
            .iter()
            .map(|(prefab, n)| ItemStack::new(*prefab, *n))
            .collect();
        let world = self.f.hub;
        let now = Instant::now();
        let credited = self.f.host.registry.credit_loot(world, S, stacks, now);
        let credited = credited.unwrap();
        assert!(credited.left.is_empty(), "{:?}", credited.left);
        self.f.host.route(credited.events, None);
        self.tick();
    }

    /// An admin gives `items`, no play: what the walk needs to hold for a request.
    fn given(&mut self, items: &[(&str, u32)]) {
        let stacks: Vec<ItemStack> = items
            .iter()
            .map(|(prefab, n)| ItemStack::new(*prefab, *n))
            .collect();
        let (store, account) = (&mut self.f.store, self.account);
        let given = self
            .f
            .host
            .grant_items(store, ADMIN, "walk", account, &stacks, "walk");
        given.unwrap();
        self.tick();
    }

    /// The player crafts `recipe` once at the station of `path` in its world, the host's ticks
    /// run on until its craft ends.
    fn craft(&mut self, recipe: &str, path: &str) {
        let station = self.entity_of(path);
        let start = Instant::now();
        self.f
            .host
            .begin_craft(&mut self.f.store, S, recipe, 1, station, start);
        for tick in 1..=60 {
            self.tick_at(start + Duration::from_millis(250 * tick));
            let crafting = self.f.host.registry().crafting(S);
            if !crafting.is_some_and(libretrv_world::crafting::Crafting::is_crafting) {
                break;
            }
        }
        self.tick();
    }

    /// `count` dungeons end for the player in its world, each a lair's chest, as the world's
    /// `QuestCompleted` reaches the host.
    fn dungeons(&mut self, count: usize, name: Option<&str>, chest: Option<ChestRole>) {
        for _ in 0..count {
            let ended = [(S, name.map(str::to_owned), chest)];
            self.f.host.world_quests_done(&mut self.f.store, &ended);
            self.tick();
        }
    }

    /// The global slot of the bag's first stack of `prefab`, its class inventory aside.
    fn global_of(&self, prefab: &str) -> i64 {
        use libretrv_world::inventory::{ContainerKind, global_slot};
        let inventory = self.f.host.registry().inventory(S).unwrap();
        let mut held = inventory
            .items()
            .filter(|(kind, _, held)| *kind != ContainerKind::Class && held.item.prefab == prefab);
        let (kind, at, _) = held.next().unwrap_or_else(|| {
            let all: Vec<_> = (inventory.items())
                .map(|(kind, at, held)| (kind, at, held.item.prefab.clone(), held.count))
                .collect();
            panic!("no {prefab} in the bag: {all:?}")
        });
        global_slot(kind, at).unwrap()
    }

    /// The bag's first stack of `prefab`: its id and its container's index.
    fn stack(&self, prefab: &str) -> (i64, u32) {
        let inventory = self.f.host.registry().inventory(S).unwrap();
        let (kind, _, slot) = (inventory.items())
            .find(|(.., slot)| slot.item.prefab == prefab)
            .unwrap_or_else(|| panic!("no {prefab} in the bag"));
        (i64::try_from(slot.item.id.0).unwrap(), kind.index())
    }

    /// The player opens the window `window` (its `activeUI`).
    fn ui(&mut self, window: &str) {
        self.f.host.active_ui(S, window);
        self.tick();
    }

    /// The player talks to the object or NPC of one of `paths` nearest the spawn.
    fn interact_any(&mut self, paths: &[String]) {
        let instance = self.f.host.registry().instance(self.f.hub).unwrap();
        let found = (instance.objects().map(|object| object.path.clone()))
            .find(|path| paths.contains(path))
            .unwrap_or_else(|| panic!("none of {paths:?} stands here"));
        self.interact(&found);
    }

    /// [`Walk::craft`], the recipe's ingredients given first.
    fn craft_with(&mut self, recipe: &str, path: &str) {
        let content = Arc::clone(self.f.host.registry().content());
        let inputs = &content.recipes.get(recipe).unwrap().inputs;
        let given: Vec<(&str, u32)> = (inputs.iter())
            .filter(|input| !input.prefab.is_empty())
            .map(|input| (input.prefab.as_str(), u32::try_from(input.count).unwrap()))
            .collect();
        self.given(&given);
        self.craft(recipe, path);
    }

    /// The first piece by path that any class may wear in one of the slot types `slots` at the
    /// player's level; `styled`, one whose model is a style of the collections (a collect
    /// unlocks it).
    fn wearable(&self, slots: &[i64], styled: bool) -> String {
        let content = self.f.host.registry().content();
        let players = self.f.host.entry.players();
        let (level, data) = (self.level(), libretrv_world::inventory::ItemData::default());
        let style = |model: &String| {
            !(players.collectables_given([(EQUIPMENT_APPEARANCE, model.as_str())])).is_empty()
        };
        let fits = |def: &&libretrv_content::tables::ItemDef| {
            let equip = def.equip.as_ref();
            !def.stackable
                && (!styled || def.blueprint.as_ref().is_some_and(style))
                && equip.is_some_and(|equip| equip.class == -1 && slots.contains(&equip.slot_type))
                && libretrv_world::gear::check(def, &data, None, 0, level).is_ok()
        };
        let mut items = content.items.items.iter();
        let found = items.find(fits).map(|def| def.path.clone());
        found.unwrap_or_else(|| panic!("no piece to wear in {slots:?} at level {level}"))
    }

    /// The player's progress in its class, the one it plays (the others have none).
    fn class_progress(&self) -> Progress {
        let progress = self.f.host.registry().player_progress(S).unwrap();
        let best = progress.into_values().max_by_key(|of| (of.level, of.xp));
        best.unwrap_or(Progress::START)
    }

    /// The player's class level.
    fn level(&self) -> u32 {
        self.class_progress().level
    }

    /// `id` is held, not done, in the record and in the client's f6.
    fn shows(&self, id: &str) {
        let held = self.record().get(id).is_some_and(|held| !held.done);
        assert!(held, "{id} not held");
        let f6 = self.client.model.held();
        assert!(f6.contains(&id), "{id} not in the client's f6");
    }

    /// The progress of the held `id`: a `metric` step's its counter past its baseline.
    fn progress(&self, id: &str) -> i64 {
        let held = self.record().get(id).expect("held");
        let book = &self.f.host.registry().content().activities;
        match book.get(id).and_then(|activity| activity.objective.metric) {
            Some(metric) => self.f.host.metric_value(S, metric) - held.baseline,
            None => held.progress,
        }
    }
}

/// C5: the walk (module docs).
#[test]
fn private_a_new_account_walks_the_golden_thread_on_the_installs_content() {
    let Some((content, grounds, hub)) = real() else {
        eprintln!("TRV_INSTALL, TRV_DUNGEON_ARCHIVE or TRV_PRIVATE_ENTRY is not set: skipped");
        return;
    };
    let book = Arc::clone(&content.activities);
    let thread = book
        .threads
        .get("golden_thread")
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        thread.first().map(String::as_str),
        Some("golden_thread_adventureworld_select_starter_class")
    );
    let f = Fixture::start_with_grounds(None, hub, Some(0), FIRST_ID, content, grounds);
    let mut f = f.on_start(true);
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(
        class_page(),
        StoreData::builtin(),
        f.host.registry().content(),
        &players,
    );
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    let mut worlds = BTreeMap::new();
    worlds.insert("hub", f.hub);
    let tutorial = f
        .host
        .serve_tutorial_world(&mut f.store, 1_795_000_000, 7, false);
    worlds.insert("tutorial", tutorial.unwrap().world.id);
    for (name, level, seed) in [("novice", 0, 42), ("adept", 1, 43), ("cursed", 2, 44)] {
        let level = ZoneLevel::new(level).unwrap();
        let made = f
            .host
            .create_tier_world(&mut f.store, ADMIN, level, Some(seed))
            .unwrap();
        worlds.insert(name, made.world.id);
    }
    let account = f.account("Alice");
    let (_, to) = outbox();
    let mut w = Walk {
        f,
        account,
        to,
        client: Client::entered(&[0x1e]),
        worlds,
    };

    // The tutorial: its first step held and shown at the entry.
    w.enter("tutorial");
    w.holds("golden_thread_adventureworld_select_starter_class");
    w.f.host
        .unlock_starter_class(&mut w.f.store, S, "PLAYERCLASS_candybarbarian")
        .unwrap();
    w.f.host.switch_class(&mut w.f.store, S, 5).unwrap();
    w.f.host.starter_class_selected(&mut w.f.store, S);
    w.tick();
    w.holds("golden_thread_adventureworld_interact_qubesly");
    assert!(!w.interact("npc/tutorial/startingzone_qubesly_scriptable_01"));
    w.holds("golden_thread_adventureworld_interact_feedtrough");
    let trough = "placeable/crafting/tutorial_startingzone_feedtrough_interactive";
    w.interact(trough);
    w.holds("golden_thread_adventureworld_harvest_feed");
    // Two sun bulbs, a relog, the third: the count kept.
    w.mined(&[("item/crafting/bulb_sun", 2)]);
    assert_eq!(w.progress("golden_thread_adventureworld_harvest_feed"), 2);
    w.enter("tutorial");
    assert_eq!(
        w.progress("golden_thread_adventureworld_harvest_feed"),
        2,
        "kept at the relog"
    );
    w.holds("golden_thread_adventureworld_harvest_feed");
    w.mined(&[("item/crafting/bulb_sun", 1)]);
    w.holds("golden_thread_adventureworld_craft_feed");
    w.craft(
        "recipe_item_consumable_tutorial_startingzone_refill_trough",
        trough,
    );
    w.holds("golden_thread_adventureworld_interact_sebastian");
    w.interact("npc/tutorial/peaceful_sebastian");
    w.holds("golden_thread_adventureworld_mining");
    w.mined(&[("item/crafting/ore_common", 8)]);
    w.holds("golden_thread_adventureworld_craft_shoes");
    w.craft(
        "recipe_item_consumable_tutorial_startingzone_horseshoes",
        "placeable/crafting/tutorial_startingzone_horseshoes_interactive",
    );
    w.holds("golden_thread_adventureworld_mount");
    let riding = crate::world::actions::Riding {
        slot: Some(12),
        kind: 0,
        shown: Some(12),
        joins: true,
    };
    w.f.host.ride(&mut w.f.store, S, riding);
    w.tick();
    w.holds("golden_thread_adventureworld_cornerstone");
    // The free plot nearest the spawn, claimed.
    let plot = {
        let instance = w.f.host.registry().instance(w.f.hub).unwrap();
        let spawn = instance.spawn();
        let far = |origin: [i32; 2]| (origin[0] as f32 - spawn.x).hypot(origin[1] as f32 - spawn.z);
        let free = instance
            .plots()
            .filter(|plot| plot.state == libretrv_world::PlotState::Free);
        let plot = free
            .min_by(|a, b| far(a.spec.origin).total_cmp(&far(b.spec.origin)))
            .unwrap();
        (i64::try_from(plot.id.0).unwrap(), plot.spec.stand())
    };
    // Claimed as the client asks: an interaction with the plot, stood at its stand.
    w.f.moved(1, plot.1);
    w.f.host.world_interaction(&mut w.f.store, S, plot.0, 1);
    w.tick();
    w.holds("golden_thread_adventureworld_interact_novice");
    let novice = "placeable/crafting/home_novice_interactive";
    w.interact(novice);
    w.holds("golden_thread_adventureworld_craft_barbershop");
    // The barbershop takes 10 Shapestone Ore, the horseshoes took the 8 mined before.
    w.mined(&[("item/crafting/ore_common", 10)]);
    w.craft("recipe_barbershop", novice);
    w.holds("golden_thread_adventureworld_interact_barbershop");
    w.interact("placeable/barbershop_interactive");
    // The owner's case: Qubesly in the tutorial's own Medieval Highlands (QF4's outposts).
    let highlands = "golden_thread_adventureworld_interact_qubesly_highlands";
    w.holds(highlands);
    assert!(!w.interact("npc/tutorial/highlands_qubesly_scriptable_01"));
    w.holds("golden_thread_adventureworld_complete_dungeon");
    w.dungeons(1, None, Some(ChestRole::Lair));
    w.holds("golden_thread_adventureworld_equip_gear");
    // Two pieces of the dungeon's gear, one drop each: one worn, one collected.
    let slots = book
        .get("golden_thread_adventureworld_equip_gear")
        .unwrap()
        .objective
        .slots
        .clone();
    let piece = w.wearable(&slots, true);
    w.given(&[(piece.as_str(), 1)]);
    w.given(&[(piece.as_str(), 1)]);
    w.f.host.equip_prefab(&mut w.f.store, S, &piece).unwrap();
    w.tick();
    w.holds("golden_thread_adventureworld_lootcollect_gear");
    // The other piece to a highlands outpost's Loot Collector, which unlocks its style.
    let before = w.f.store.profile().collection_rows(account).unwrap();
    let collector = w.entity_of("placeable/crafting/deconstructor_interactive");
    let other = w.global_of(&piece);
    let collect = super::super::deconstruct::Deconstruct {
        operation: super::super::deconstruct::Operation::Collect,
        items: vec![(other, 1)],
        station: collector,
    };
    w.f.host.deconstruct(&mut w.f.store, S, &collect).unwrap();
    w.tick();
    w.holds("golden_thread_adventureworld_apply_style");
    // The style the collect unlocked, worn.
    let rows = w.f.store.profile().collection_rows(account).unwrap();
    let style = rows
        .iter()
        .find(|row| !before.contains(row) && row.0 != "badge");
    let style = style
        .unwrap_or_else(|| panic!("no style collected: {rows:?}"))
        .1
        .clone();
    // Put over its gear from the collections window (`Equip (0, name)`).
    w.f.host.style(&mut w.f.store, S, &style, true).unwrap();
    w.tick();

    // The hub and the thread's first worlds.
    w.holds("golden_thread_adventureworld_hub");
    w.enter("hub");
    w.holds("golden_thread_00_interact");
    w.interact("npc/hub/qubesly_scriptable_01");
    w.holds("golden_thread_01_requestworld");
    w.enter("novice");
    w.holds("golden_thread_02_metric");
    w.dungeons(1, None, Some(ChestRole::Lair));
    w.holds("golden_thread_03_metric");
    w.dungeons(1, None, Some(ChestRole::Lair));
    w.holds("golden_thread_04_interact");
    w.enter("hub");
    w.interact("npc/hub/qubesly_scriptable_02");
    w.holds("golden_thread_05_activeUI");
    w.ui("ClaimsUI");
    w.holds("golden_thread_06_activeUI");
    w.ui("StoreUI");
    w.holds("golden_thread_07_requestworld");
    w.enter("adept");
    w.holds("golden_thread_08_interact");
    w.interact("placeable/friendstone_interactive");
    // Six dungeons, three here, a world transfer, three in the Novice world: the count kept.
    let nine = "golden_thread_09_metric";
    w.holds(nine);
    w.dungeons(3, None, Some(ChestRole::Lair));
    assert_eq!(w.progress(nine), 3);
    w.enter("novice");
    assert_eq!(w.progress(nine), 3, "kept through the transfer");
    w.holds(nine);
    w.dungeons(3, None, Some(ChestRole::Lair));
    w.holds("golden_thread_10_interact");
    w.enter("hub");
    w.interact("npc/hub/qubesly_scriptable_03");
    w.holds("golden_thread_11_activeUI");
    w.ui("ActivityTrackerUI");
    w.holds("golden_thread_12_activeUI");
    w.ui("WelcomeUI");
    w.holds("golden_thread_13_requireworld");
    w.enter("cursed");
    w.holds("golden_thread_14_interact");
    let agents = book
        .get("golden_thread_14_interact")
        .unwrap()
        .objective
        .targets
        .clone();
    w.interact_any(&agents);
    w.holds("golden_thread_15_metric");
    w.dungeons(6, None, Some(ChestRole::Lair));
    w.holds("golden_thread_16_metric");
    w.mined(&[("item/crafting/ore_common", 10)]);
    w.holds("golden_thread_17_interact");
    w.enter("hub");
    w.interact("npc/hub/qubesly_scriptable_04");

    // Ringcrafting's first rank, which every player holds, completes 18 at its hold (QF2's
    // standing). A ring a dungeon dropped, worn.
    assert!(w.record().reached("golden_thread_18_professionRank"));
    w.holds("golden_thread_19_equipped");
    let ring = w.wearable(&[RING], false);
    w.given(&[(ring.as_str(), 1)]);
    w.f.host.equip_prefab(&mut w.f.store, S, &ring).unwrap();
    w.tick();
    let gearcraft = "placeable/crafting/workbench_gearcrafting_interactive";
    w.holds("golden_thread_19_gearcraft_interact_bench");
    w.interact(gearcraft);
    w.holds("golden_thread_19_gearcraft_interact_npc");
    w.interact("npc/hub/merchant_gearcrafting");
    w.holds("golden_thread_19_gearcraft_craft");
    w.craft_with("recipe_gearcrafting_hat_00", gearcraft);
    w.holds("golden_thread_19_gearcraft_openlootbox");
    let (vault, bag) = w.stack("item/lootbox/gearcrafting");
    w.f.host
        .open_box(&mut w.f.store, S, vault, bag, lockbox_rule::FREE)
        .unwrap();
    w.tick();
    w.holds("golden_thread_20_interact");
    w.interact("npc/hub/qubesly_scriptable_05");
    w.holds("golden_thread_21_interact");
    w.interact("placeable/matchmaker_delve_public_interactive");

    // A delve's first floor: its boss's quest, as its world ends it. Its completion opens the
    // expertise threads, the gems thread's first step a class level of 10; the player stands at
    // level 9, and the experience the completion pays (22's and its gates') levels it into that
    // step, which completes in the same change.
    w.holds("golden_thread_22_quest");
    let gems = "expertise_gems_01";
    assert_eq!(w.level(), 9, "{:?}", w.class_progress());
    let alice = w.account;
    let order = DelveOrder::private(&DelveData::builtin().world, 23, vec![alice]);
    let delve =
        w.f.host
            .serve_delve(&mut w.f.store, &order, 7, 1_000)
            .unwrap()
            .world
            .id;
    w.worlds.insert("delve", delve);
    w.enter("delve");
    assert!(!w.record().reached(gems));
    let _ = w.f.host.registry.delve_tier_start(delve, 0, Instant::now());
    let plans = w.f.host.registry.delve_mut(delve).unwrap().plans_mut();
    let boss = plans.made(0).unwrap().lair_entry();
    let ended = [(S, Some(boss), Some(ChestRole::DelveTier))];
    w.f.host.world_quests_done(&mut w.f.store, &ended);
    assert!(w.record().reached("golden_thread_22_quest"));
    assert_eq!(w.level(), 10, "22's completion levelled the player");
    assert!(w.record().reached(gems), "{gems} completed in 22's change");
    w.tick();
    w.holds("golden_thread_23_interact");
    let (thread, at) = book.thread_of(gems).unwrap();
    let after_gems = book.threads[thread][at + 1].clone();
    w.shows(&after_gems);

    // Each thread 22 opened holds its first step, shown (the gems thread's next, its first done).
    let opened = book.by_id.values().filter(|gate| {
        let gate = &gate.objective;
        gate.kind.eq_ignore_ascii_case("adventurecompleted")
            && gate.targets.iter().any(|of| of == "golden_thread_22_quest")
    });
    let mut firsts = Vec::new();
    for gate in opened {
        // A thread of the install's, else one trvd orders (data/golden_thread.yaml).
        let made = ThreadData::builtin()
            .made_threads
            .values()
            .filter(|made| made.on);
        let mut made = made.map(|made| made.steps.as_slice());
        let steps = match book.thread_of(&gate.id) {
            Some((thread, _)) => book.threads[thread].as_slice(),
            None => match made.find(|steps| steps.contains(&gate.id)) {
                Some(steps) => steps,
                // An adventure a giver offers once 22 is done, no gate of a thread.
                None => continue,
            },
        };
        let at = steps.iter().position(|step| *step == gate.id).unwrap();
        let Some(first) = steps.get(at + 1) else {
            continue;
        };
        assert!(w.record().reached(&gate.id), "{}: its gate", gate.id);
        firsts.push(first.clone());
    }
    assert!(firsts.len() >= 10, "{firsts:?}");
    for first in &firsts {
        let first = if first == gems {
            after_gems.as_str()
        } else {
            first.as_str()
        };
        w.shows(first);
    }
    // Back in the hub, Amberine's talk completes 23.
    w.enter("hub");
    w.holds("golden_thread_23_interact");
    w.interact("npc/hub/amberine_scriptable_01");
    assert!(w.record().reached("golden_thread_23_interact"));
    // Those whose first step is a talk in the hub: each talked to, each step done.
    for (step, npc) in [
        ("expertise_fishing_00", "npc/merchant_hubpirate"),
        (
            "expertise_gearcrafting_00_interact",
            "npc/hub/merchant_gearcrafting",
        ),
        ("expertise_martialarts_01", "npc/hub/merchant_martialarts"),
        ("expertise_mysticism_01", "npc/hub/merchant_mysticism"),
        ("expertise_starchart_00", "npc/chloromancer_progression_hub"),
        ("visit_cranny_00", "npc/monkey_merchant_cranny_hub"),
    ] {
        w.interact(npc);
        assert!(w.record().reached(step), "{step}: {npc}'s talk");
    }
}
