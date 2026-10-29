//! The ECS migration's trace (docs/ecs-plan.md, E5 to E10; it goes at E11): a fixed run through the
//! registry on made-up content (`common`, `worlds::template`: an edit there moves it), one line per
//! event, in order, compared with trace.txt. A line is the milliseconds since the start, the
//! session told and the event's Debug form: floats to five places, times as `t` and milliseconds
//! (Linux only), made-up prefabs by their last part, other strings, accounts and inherited stats as
//! `_`, each health a percentage of the first entity's maximum; a kind that may hold a profile's
//! values shows its name alone. `cargo test -p trove-world --test it trace -- --ignored` names the
//! first differing line; `TROVE_TRACE_RECORD=1` records anew, only after a reviewed feature commit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::blueprint::{Blueprint, Colour, Voxel};
use trove_content::tables::*;
use trove_store::{Store, WorldKind};
use trove_world::abilities::AbilityInput;
use trove_world::combat::{CRITICAL_HIT_CHANCE, DOUBLE_HIT_CHANCE};
use trove_world::dungeon_runs::{Prop, stand};
use trove_world::dungeons::{Kits, MemoryPieces, Spot, own_lair};
use trove_world::worlds::{Biome, TierWorld, ZoneLevel};
use trove_world::{
    AdventureGround, ColumnSet, ColumnTerrain, EntityId, MobAttack, MobSeed, Outgoing, PlayerSeed,
    Position, Registry, Rotation, SessionId, Strike, WorldContent, WorldEvent, WorldFactory,
    WorldSpec, WorldTarget,
};

use crate::common::{admin, firefly_attack, flat_worlds, ids, joined_entity, mob, options};

// The made-up prefabs, each a prefab key already.
const SHOOTER: &str = "abilities/trace/shooter";
const BULLET: &str = "abilities/trace/bullet";
const BURN: &str = "abilities/trace/burn";
const DROP: &str = "abilities/trace/drop";
const ICICLE: &str = "abilities/trace/icicle";
const BLAST: &str = "abilities/trace/blast";
const SHIELD: &str = "abilities/trace/shield";

/// The kinds a line shows in full: they hold only ids, places, times, made-up prefabs and health.
const SHOWN: &str = "Joined PlayerSpawned PlayerDespawned PlayerMoved MobSpawned MobActivated \
    MobMoved MobPosition MobVelocity MobShot BulletStopped BulletGone MobPace MobCast MobTurned \
    MobState MobAttack MobHealed MobHealth MobHit MobRemoved PlayerHurt HealthRegenerated \
    PlayerDied Knockout RespawnAllowed PlayerRespawned PropSpawned PropHit PropRemoved \
    EffectAdded EffectRefreshed EffectRemoved NothingDealt MobAiFlags BulletFired \
    AbilityEntitySpawned AbilityEntityGone InteractionStarted InteractionEnded";

#[test]
#[ignore = "the ECS migration's trace, run by name (module docs)"]
fn the_run_matches_its_baseline() {
    let mut run = Run::new();
    run.mobs_and_a_firefly();
    run.bullet_icicles_and_blasts();
    run.boss_and_chest();
    run.late_join_and_transfer_back();
    compare(&run.lines);
}

impl Run {
    /// Sessions 5 and 7 at the hub's spawn, two fae and a firefly beside them; 5 strikes three
    /// times, the last killing the fae. The firefly, of a million health, lives on.
    fn mobs_and_a_firefly(&mut self) {
        self.lines.push("== mobs and a firefly".into());
        self.join(0, 5);
        self.join(0, 7);
        self.spawn(0, 5, mob("fae", 1100.0), 2);
        let shooting = mob("firefly", 1e6).with_attack(MobAttack::Ranged(firefly_attack()));
        self.spawn(0, 5, shooting, 1);
        for ms in (40..=3_000).step_by(40) {
            let events = self.registry.tick(self.at(ms));
            self.note(ms, events);
            match ms {
                600 => self.strike(ms, Strike::Ability, None),
                1_200 => self.strike(ms, Strike::Swing { yaw: None }, None),
                2_400 => self.strike(ms, Strike::Ability, Some(&hit(5_000, "").hit)),
                _ => {}
            }
        }
    }

    /// Two fae beside 5, whose bullet burns one. Each of the burn's ticks drops an icicle on it,
    /// whose impact is a blast that hits both and shields each, so that the next tick is taken.
    fn bullet_icicles_and_blasts(&mut self) {
        self.lines.push("== a bullet, icicles, blasts".into());
        self.spawn(3_040, 5, mob("fae", 1100.0), 2);
        for ms in (3_040..=6_000).step_by(40) {
            let events = self.registry.tick(self.at(ms));
            self.note(ms, events);
            if ms == 3_200 {
                let begin = AbilityInput::Begin {
                    item: 77,
                    counter: 1,
                    path: SHOOTER.into(),
                };
                let shot = AbilityInput::Shot {
                    counter: 1,
                    origin: [0.5, 33.2, 0.5],
                    direction: [1.0, 0.0, 0.0],
                };
                for (ms, input) in [(ms, begin), (ms + 10, shot)] {
                    let (who, now) = (SessionId(5), self.at(ms));
                    let events = self.registry.ability_input(who, input, now);
                    self.note(ms, events);
                }
            }
        }
    }

    /// 5 goes to the Adept world beside its dungeon's boss. Two blows fell what is near, the
    /// boss among them, and of four swings at the chest where it fell the third breaks it.
    fn boss_and_chest(&mut self) {
        self.lines.push("== a boss and its chest".into());
        let adept = ZoneLevel::new(1).unwrap();
        let world = self.registry.tier_world(&mut self.store, adept).unwrap();
        self.change_world(6_000, WorldTarget::Id(world));
        let row = self.store.worlds().get(world).unwrap().unwrap();
        let ground = ground(TierWorld::of_row(&row).unwrap());
        let spots = ground.mapped_dungeons().remove(0).1.spots();
        let (_, boss) = spots.iter().find(|(spot, _)| *spot == Spot::Boss).unwrap();
        let here = stand(*boss);
        let (who, to) = (SessionId(5), Position::new(here[0] + 1.5, here[1], here[2]));
        let moved = self.registry.move_player(who, to, Rotation::default());
        self.note(6_000, moved.unwrap());
        let blow = hit(100_000, "").hit;
        for ms in (6_040..=9_000).step_by(40) {
            let events = self.registry.tick(self.at(ms));
            self.note(ms, events);
            match ms {
                7_200 | 7_400 => self.strike(ms, Strike::Ability, Some(&blow)),
                7_800 | 8_200 | 8_600 | 9_000 => self.strike(ms, Strike::Swing { yaw: None }, None),
                _ => {}
            }
        }
    }

    /// Session 2, below 5 and 7, joins the hub and is shown what is there; 5 comes back.
    fn late_join_and_transfer_back(&mut self) {
        self.lines.push("== a late join, a transfer back".into());
        self.join(9_040, 2);
        self.change_world(9_080, WorldTarget::Hub);
        for ms in (9_080..=10_000).step_by(40) {
            let events = self.registry.tick(self.at(ms));
            self.note(ms, events);
        }
    }
}

/// The registry, its store and the lines so far.
struct Run {
    store: Store,
    registry: Registry,
    t0: Instant,
    lines: Vec<String>,
    /// The maxima the percentages are of: players' at their arrivals, mobs' and props' at birth.
    maxes: BTreeMap<EntityId, f64>,
}

impl Run {
    /// The hub flat stone without a plaza, the adventure worlds on their ground with [`kits`].
    fn new() -> Self {
        let content = content();
        let mut flat = flat_worlds(&content.blocks);
        flat.hub.terrain.plaza_radius = None;
        let blocks = content.blocks.clone();
        let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
            let mut setup = flat.setup(spec)?;
            if spec.kind == WorldKind::Adventure
                && let Some(world) = spec.tier
            {
                let ground = ground(world);
                let spawn = ground.spawn_column();
                let set = ColumnSet::adventure(ground, [spawn])?;
                setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
            }
            Ok(setup)
        });
        let mut store = Store::open_in_memory().unwrap();
        let mut registry = Registry::new(content, factory, options(), ids());
        registry.ensure_hub(&mut store).unwrap();
        Self {
            store,
            registry,
            t0: Instant::now(),
            lines: Vec::new(),
            maxes: BTreeMap::new(),
        }
    }

    fn at(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    /// `events` at `ms`, a line each.
    fn note(&mut self, ms: u64, events: Vec<Outgoing>) {
        for out in &events {
            let line = self.line(&out.event);
            self.lines.push(format!("{ms:>5} s{} {line}", out.to.0));
        }
    }

    /// A made-up account joins the hub as `session`: no map columns, bullets at their shooter's
    /// speed (stat 27 at 1), half its hits critical and three in ten double.
    fn join(&mut self, ms: u64, session: u64) {
        let glyph = format!("test-glyph-{session:04}");
        let account = self.store.accounts().allow(admin(), &glyph, None).unwrap();
        let mut seed = PlayerSeed::new(account.id).with_columns(false);
        seed.base_stats[27] = 1.0;
        seed.base_stats[CRITICAL_HIT_CHANCE] = 500.0;
        seed.base_stats[DOUBLE_HIT_CHANCE] = 300.0;
        let who = SessionId(session);
        let joined = self.registry.join_hub(&mut self.store, who, seed).unwrap();
        self.arrived(ms, session, joined);
    }

    /// `events` of `session`'s arrival at `ms`, its maximum health first, then the mobs shown.
    fn arrived(&mut self, ms: u64, session: u64, events: Vec<Outgoing>) {
        let max = self.registry.player_health(SessionId(session)).unwrap().max;
        self.maxes.insert(joined_entity(&events, session), max);
        self.note(ms, events);
        let shown = self.registry.show_mobs(SessionId(session), self.at(ms));
        self.note(ms, shown.unwrap());
    }

    /// Session 5 goes to `target` at `ms`.
    fn change_world(&mut self, ms: u64, target: WorldTarget) {
        let (store, registry) = (&mut self.store, &mut self.registry);
        let decision = registry.request_world_change(store, SessionId(5), &target);
        let outcome = registry.transfer(store, &decision.unwrap()).unwrap();
        self.note(ms, outcome.departure.events);
        self.arrived(ms, 5, outcome.events);
    }

    fn spawn(&mut self, ms: u64, session: u64, seed: MobSeed, count: usize) {
        let (who, now) = (SessionId(session), self.at(ms));
        let spawned = self.registry.spawn_mobs(who, seed, count, now).unwrap();
        self.note(ms, spawned.events);
    }

    fn strike(&mut self, ms: u64, strike: Strike, damage: Option<&DamageInfo>) {
        let (who, now, sees) = (SessionId(5), self.at(ms), |_| true);
        let outcome = self.registry.strike(who, strike, damage, now, &sees);
        self.note(ms, outcome.unwrap().events);
    }

    /// `event`'s line (module docs).
    fn line(&mut self, event: &WorldEvent) -> String {
        let debug = format!("{event:.5?}");
        let kind = debug.split([' ', '(']).next().unwrap_or_default();
        if !SHOWN.split_whitespace().any(|shown| shown == kind) {
            return kind.to_owned();
        }
        if let WorldEvent::MobSpawned(view) = event {
            self.maxes.insert(view.entity, view.max_health);
        }
        if let WorldEvent::PropSpawned { entity, health, .. } = event {
            self.maxes.entry(*entity).or_insert(f64::from(*health));
        }
        let first = debug.split_once("EntityId(").map(|(_, id)| id);
        let first = first.and_then(|id| id.split_once(')')?.0.parse().ok());
        let max = first.and_then(|id| self.maxes.get(&EntityId(id)).copied());
        strings(&fields(&times(&debug, self.t0), max.unwrap_or(f64::NAN)))
    }
}

/// `text` with each instant (Linux's Debug form: `Instant { tv_sec: S, tv_nsec: N }`) as `t` and
/// the milliseconds since `t0`.
fn times(text: &str, t0: Instant) -> String {
    let nanos = |piece: &str| {
        let (secs, rest) = piece.split_once(", tv_nsec: ").unwrap();
        let (nanos, rest) = rest.split_once(" }").unwrap();
        let at = secs.parse::<i128>().unwrap() * 1_000_000_000 + nanos.parse::<i128>().unwrap();
        (at, rest.to_owned())
    };
    let start = nanos(&format!("{t0:?}")["Instant { tv_sec: ".len()..]).0;
    let mut pieces = text.split("Instant { tv_sec: ");
    let mut out = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        let (at, rest) = nanos(piece);
        out += &format!("t{:.1}{rest}", (at - start) as f64 / 1e6);
    }
    out
}

/// `debug` with each health field's value (a hit's `amount` too) as a percentage of `max`, and an
/// account and an ability entity's inherited stats (a player's maximum health among them) as `_`.
fn fields(debug: &str, max: f64) -> String {
    let mut pieces = debug.split(": ");
    let mut out = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        let field = out.rsplit([' ', '{', '(']).next().unwrap_or_default();
        let health = ["health", "health_after", "max_health", "amount"].contains(&field);
        let hidden = match field {
            "account" => piece.find(')'),
            "values" => piece.find(']'),
            _ => None,
        };
        let end = piece.find([',', ' ']).unwrap_or(piece.len());
        match (hidden, piece[..end].parse::<f64>()) {
            (Some(end), _) => out += &format!(": _{}", &piece[end + 1..]),
            (None, Ok(value)) if health => {
                out += &format!(": {:.2}%{}", 100.0 * value / max, &piece[end..]);
            }
            _ => out += &format!(": {piece}"),
        }
    }
    out
}

/// `text` with each string as its last path part, `_` for one without: no name gets through.
fn strings(text: &str) -> String {
    let pieces = text.split('"').enumerate();
    let tidy = |(k, piece): (usize, &str)| match piece.rsplit_once('/') {
        _ if k % 2 == 0 => piece.to_owned(),
        Some((_, last)) => last.to_owned(),
        None => "_".to_owned(),
    };
    pieces.map(tidy).collect()
}

/// Compares `lines` with the baseline, or writes it under `TROVE_TRACE_RECORD` (module docs).
fn compare(lines: &[String]) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/it/trace.txt");
    if std::env::var_os("TROVE_TRACE_RECORD").is_some() {
        return std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    }
    let baseline = std::fs::read_to_string(&path).expect("no baseline: TROVE_TRACE_RECORD=1");
    let was: Vec<&str> = baseline.lines().collect();
    let line = |k: usize| [was.get(k).copied(), lines.get(k).map(String::as_str)];
    let Some(k) = (0..was.len().max(lines.len())).find(|&k| line(k)[0] != line(k)[1]) else {
        return;
    };
    let ([a, b], n) = (line(k).map(|text| text.unwrap_or("<end>")), k + 1);
    panic!("the trace differs at line {n}\n  baseline: {a}\n  now:      {b}");
}

/// The fixture content, the made-up shooter and prefabs, and the chest's prefab (MaxHealth 3).
fn content() -> Arc<WorldContent> {
    let base = crate::common::content();
    let chest = Prefab {
        path: prefab_key(base.data.prop_prefab(Prop::Chest(Biome::Sea))),
        stats: Some(vec![0.0, 0.0, 3.0]),
        ..Prefab::default()
    };
    let sphere = Some(MeleeShape::Sphere { radius: 0.25 });
    let bullet = projectile(BULLET, sphere, hit(100, BURN), 0.0);
    // It falls at 24 blocks/s²; where it lands its impact is the blast, with two caster stats.
    let mut icicle = projectile(ICICLE, None, hit(0, ""), -24.0);
    icicle.spawner = Some(Spawner {
        prefab: BLAST.into(),
        stats: vec![1, 7],
        ..Spawner::default()
    });
    let blast = Prefab {
        path: BLAST.into(),
        components: vec![0x2E, 0xB2],
        explosion: Some(Explosion {
            hit: hit(50, SHIELD),
            shape: Some(MeleeShape::Sphere { radius: 3.2 }),
            max_targets: 100,
        }),
        ..Prefab::default()
    };
    let dot = DamageOverTime {
        start: hit(0, ""),
        end: hit(0, ""),
        tick: hit(10, DROP),
        interval: 0.5,
    };
    let stats = StatEffect {
        modifiers: Vec::new(),
        holder_is_source: false,
    };
    let shield = Shield {
        uses: 1,
        threshold: 0.0,
        field_6: String::new(),
        field_7: -1.0,
        consumed: true,
        field_11: false,
        clamp_min: 0.0,
        clamp_max: 0.0,
        min_distance: 0,
        max_distance: 0,
    };
    // The icicle at its holder, its owner, team and stats handed on.
    let drop = SpawnPrefabs {
        spawn_type: 0,
        rank: 0,
        place: "Basic".to_owned(),
        prefabs: vec![ICICLE.into()],
        stats: vec![1],
        field_14: Vec::new(),
        field_18: Vec::new(),
        flags: [true, true, true, false, false, false],
    };
    let prefabs = Prefabs::from_prefabs([
        chest,
        bullet,
        icicle,
        blast,
        effect(BURN, 0x138, 2.0, EffectDetail::Damage(Box::new(dot))),
        effect(SHIELD, 0x106, 5.0, EffectDetail::Shield { stats, shield }),
        effect(DROP, 0x11A, f32::MIN, EffectDetail::Spawn(drop)),
    ]);
    let shooter = Shooter {
        speed: 30.0,
        life: 1.0,
        bullets: vec![BULLET.into()],
        ..Shooter::default()
    };
    let shooter = AbilityUse {
        path: SHOOTER.into(),
        components: vec![0xBA],
        kind: UseKind::Shooter(shooter),
        ..AbilityUse::default()
    };
    let uses = AbilityUses::from_uses([shooter]).with_readiness(&prefabs);
    Arc::new((*base).clone().with_abilities(uses).with_prefabs(prefabs))
}

/// A hit of `flat` physical damage, its effect `on_hit` (none for "").
fn hit(flat: i64, on_hit: &str) -> DamageParameters {
    DamageParameters {
        hit: DamageInfo {
            flat,
            damage_type: 0,
            ..DamageInfo::DEFAULT
        },
        on_hit: on_hit.into(),
        second_effect: String::new(),
    }
}

fn projectile(path: &str, shape: Option<MeleeShape>, hit: DamageParameters, fall: f32) -> Prefab {
    Prefab {
        path: path.into(),
        components: vec![0x2E, 0xAE],
        projectile: Some(Projectile {
            life: 9.0,
            hit,
            impact_vfx: String::new(),
            impact_sound: String::new(),
            mask: 0x40F,
            shape,
            field_19: -1,
        }),
        gravity: Some(fall),
        ..Prefab::default()
    }
}

fn effect(path: &str, component: u64, duration: f32, detail: EffectDetail) -> Prefab {
    let base = EffectBase {
        world_check: true,
        duration,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        factor: 1.0,
    };
    Prefab {
        path: path.into(),
        components: vec![component],
        effect: Some(Effect {
            component,
            base,
            detail,
        }),
        ..Prefab::default()
    }
}

fn ground(world: TierWorld) -> AdventureGround {
    let ground = AdventureGround::new(world, crate::worlds::template()).unwrap();
    ground.with_dungeons(kits())
}

/// One of troved's own lairs in every biome, of a 9 × 9 floor: its boss, its completion portal
/// and four mobs on the ground around it.
fn kits() -> Kits {
    let (r, g, b) = (0x30, 0x40, 0x50);
    let colour = Colour { r, g, b };
    let floor = (0..81).map(|k| Voxel {
        pos: [k / 9, 0, k % 9],
        block_type: 21,
        colour,
        flags: 0,
    });
    let blueprint = Blueprint {
        version: 1,
        origin: None,
        bounds: None,
        voxels: floor.collect(),
        entities: Vec::new(),
    };
    let (kit, cells) = own_lair("room", "room.blueprint", &blueprint).unwrap();
    let mut source = MemoryPieces::new();
    source.insert(PathBuf::from("room.blueprint"), cells);
    Kits::with_biomes(vec![(kit, Biome::ALL.to_vec())], Arc::new(source))
}
