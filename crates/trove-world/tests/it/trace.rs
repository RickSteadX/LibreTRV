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
use trove_world::ability_entities::ShotHit;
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
    MobMoved MobPosition MobVelocity BulletStopped MobPace MobCast MobTurned \
    MobState MobAttack MobHealed MobHealth MobHit MobRemoved PlayerHurt HealthRegenerated \
    PlayerDied Knockout RespawnAllowed PlayerRespawned PropSpawned PropHit PropRemoved \
    EffectAdded EffectRefreshed EffectRemoved NothingDealt MobAiFlags BulletFired \
    AbilityEntitySpawned AbilityEntityGone InteractionStarted InteractionEnded AllySpawned \
    AllyMoved AllyGone";

#[test]
#[ignore = "the ECS migration's trace, run by name (module docs)"]
fn the_run_matches_its_baseline() {
    let mut run = Run::new();
    run.mobs_and_a_firefly();
    run.bullet_icicles_and_blasts();
    run.boss_and_chest();
    run.late_join_and_transfer_back();
    run.pvp_a_death_and_a_knockout();
    run.an_ally_and_two_kills();
    run.a_mob_kills_a_player();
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
        self.ticks(40, 3_000, |run, ms| match ms {
            600 => run.strike(ms, Strike::Ability, None),
            1_200 => run.strike(ms, Strike::Swing { yaw: None }, None),
            2_400 => run.strike(ms, Strike::Ability, Some(&hit(5_000, "").hit)),
            _ => {}
        });
    }

    /// Two fae beside 5, whose bullet burns one. Each of the burn's ticks drops an icicle on it,
    /// whose impact is a blast that hits both and shields each, so that the next tick is taken.
    fn bullet_icicles_and_blasts(&mut self) {
        self.lines.push("== a bullet, icicles, blasts".into());
        self.spawn(3_040, 5, mob("fae", 1100.0), 2);
        self.ticks(3_040, 6_000, |run, ms| {
            if ms == 3_200 {
                run.shoot(ms, 1, [0.5, 33.2, 0.5]);
            }
        });
    }

    /// 5 goes to the Adept world beside its dungeon's boss. Two blows fell what is near, the
    /// boss among them, and of four swings at the chest where it fell the third breaks it.
    fn boss_and_chest(&mut self) {
        self.lines.push("== a boss and its chest".into());
        let adept = ZoneLevel::new(1).unwrap();
        let world = self.registry.tier_world(&mut self.store, adept).unwrap();
        self.change_world(6_000, 5, WorldTarget::Id(world));
        let row = self.store.worlds().get(world).unwrap().unwrap();
        let ground = ground(TierWorld::of_row(&row).unwrap());
        let spots = ground.mapped_dungeons().remove(0).1.spots();
        let (_, boss) = spots.iter().find(|(spot, _)| *spot == Spot::Boss).unwrap();
        let here = stand(*boss);
        let (who, to) = (SessionId(5), Position::new(here[0] + 1.5, here[1], here[2]));
        let moved = self
            .registry
            .move_player(who, to, Rotation::default(), [0.0; 3]);
        self.note(6_000, moved.unwrap());
        let blow = hit(100_000, "").hit;
        self.ticks(6_040, 9_000, |run, ms| match ms {
            7_200 | 7_400 => run.strike(ms, Strike::Ability, Some(&blow)),
            7_800 | 8_200 | 8_600 | 9_000 => run.strike(ms, Strike::Swing { yaw: None }, None),
            _ => {}
        });
    }

    /// Session 2, below 5 and 7, joins the hub and is shown what is there; 5 comes back.
    fn late_join_and_transfer_back(&mut self) {
        self.lines.push("== a late join, a transfer back".into());
        self.join(9_040, 2);
        self.change_world(9_080, 5, WorldTarget::Hub);
        self.ticks(9_080, 10_000, |_, _| {});
    }

    /// 5 and 7 go to a flat world of their own and 2 leaves. With PvP on, 5's strike and shot hurt
    /// 7; two fae come, a shot meets the one on 7's spot first, and a blow kills the other and 7.
    /// 7 respawns once it may, and with deaths off the blow knocks it out. With PvP off neither
    /// strike nor bullet touches 7; with it on, a strike leaves 7 weak and 5's bullet, its burn
    /// and a blast finish it.
    fn pvp_a_death_and_a_knockout(&mut self) {
        self.lines.push("== PvP, a death, a knockout".into());
        let (store, kind) = (&mut self.store, WorldKind::Adventure);
        let arena = self.registry.create_world(store, "arena", kind, None);
        let arena = arena.unwrap().id;
        self.change_world(10_040, 5, WorldTarget::Id(arena));
        self.change_world(10_040, 7, WorldTarget::Id(arena));
        let gone = self.registry.leave(&mut self.store, SessionId(2)).unwrap();
        self.note(10_040, gone.events);
        let pvp = |run: &mut Self, on| {
            let (registry, store) = (&mut run.registry, &mut run.store);
            registry.set_pvp(store, admin(), arena, on, None).unwrap();
        };
        pvp(self, true);
        self.walk(10_040, 7, [3.5, 0.5]);
        let [poke, weaken, blow] = [100, 850, 100_000].map(|flat| hit(flat, "").hit);
        let (origin, direction) = ([0.5, 33.2, 0.5], [1.0, 0.0, 0.0]);
        let shot = Strike::Shot { origin, direction };
        self.ticks(10_080, 17_400, |run, ms| match ms {
            10_200 => run.strike(ms, Strike::Ability, Some(&poke)),
            10_280 => run.strike(ms, shot.clone(), Some(&poke)),
            10_320 => run.spawn(ms, 5, mob("fae", 50.0), 2),
            10_360 => run.strike(ms, shot.clone(), Some(&poke)),
            10_400 => run.strike(ms, Strike::Ability, Some(&blow)),
            13_400 => {
                run.respawn(ms, 7);
                run.walk(ms, 7, [3.5, 0.5]);
                run.registry.set_player_death(false);
            }
            13_600 => run.strike(ms, Strike::Ability, Some(&blow)),
            13_760 => {
                run.registry.set_player_death(true);
                pvp(run, false);
            }
            13_800 => run.strike(ms, Strike::Ability, Some(&poke)),
            14_000 => run.shoot(ms, 2, origin),
            15_000 => pvp(run, true),
            15_200 => run.strike(ms, Strike::Ability, Some(&weaken)),
            15_400 => run.shoot(ms, 3, origin),
            _ => {}
        });
    }

    /// 5's ally comes beside it, follows it a few blocks and after a long walk is put back beside
    /// it, where a fae falls to 5's bullet and another to the burn its bullet left, a kill that
    /// levels 5 up; the ally goes.
    fn an_ally_and_two_kills(&mut self) {
        self.lines.push("== an ally and two kills".into());
        let npc = Some("collections/pet/trace_npc".to_owned());
        let ally = self.registry.set_ally(SessionId(5), npc, self.at(17_440));
        self.note(17_440, ally.unwrap().1);
        self.ticks(17_480, 20_800, |run, ms| match ms {
            17_600 => run.walk(ms, 5, [0.5, -7.5]),
            18_400 => run.walk(ms, 5, [0.5, 30.5]),
            18_600 => run.spawn(ms, 5, mob("fae", 50.0), 1),
            18_800 => run.shoot(ms, 4, [0.5, 33.2, 30.5]),
            19_400 => run.spawn(ms, 5, mob("fae", 205.0), 1),
            19_600 => run.shoot(ms, 5, [0.5, 33.2, 30.5]),
            20_800 => {
                let gone = run.registry.set_ally(SessionId(5), None, run.at(ms));
                run.note(ms, gone.unwrap().1);
            }
            _ => {}
        });
    }

    /// 7 respawns, a strike of 5's from a few blocks off leaves it weak, and a fae beside it,
    /// nearer 7 than 5, kills it with a swing and gives up; it is taken away on its walk home.
    fn a_mob_kills_a_player(&mut self) {
        self.lines.push("== a mob kills a player".into());
        let weaken = hit(980, "").hit;
        self.ticks(20_840, 22_400, |run, ms| match ms {
            20_840 => {
                run.respawn(ms, 7);
                run.walk(ms, 5, [0.5, -2.5]);
                run.strike(ms, Strike::Ability, Some(&weaken));
            }
            20_880 => run.spawn(ms, 7, mob("fae", 1100.0), 1),
            22_400 => {
                let gone = run.registry.despawn_mobs(SessionId(5), run.at(ms));
                run.note(ms, gone.unwrap().events);
            }
            _ => {}
        });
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

    /// `session` goes to `target` at `ms`.
    fn change_world(&mut self, ms: u64, session: u64, target: WorldTarget) {
        let (store, registry) = (&mut self.store, &mut self.registry);
        let decision = registry.request_world_change(store, SessionId(session), &target);
        let outcome = registry.transfer(store, &decision.unwrap()).unwrap();
        self.note(ms, outcome.departure.events);
        self.arrived(ms, session, outcome.events);
    }

    /// `session` walks to `x`, `z` on the ground at `ms`.
    fn walk(&mut self, ms: u64, session: u64, [x, z]: [f32; 2]) {
        let (who, to) = (SessionId(session), Position::new(x, 32.0, z));
        let moved = self
            .registry
            .move_player(who, to, Rotation::default(), [0.0; 3]);
        self.note(ms, moved.unwrap());
    }

    /// `session`'s respawn at `ms`; a refusal shows no line, so that the run goes on to differ.
    fn respawn(&mut self, ms: u64, session: u64) {
        let back = self.registry.respawn(SessionId(session), self.at(ms));
        self.note(ms, back.unwrap_or_default());
    }

    /// The ticks every 40 ms from `from` to `to`, `then` after each.
    fn ticks(&mut self, from: u64, to: u64, mut then: impl FnMut(&mut Self, u64)) {
        for ms in (from..=to).step_by(40) {
            let events = self.registry.tick(self.at(ms));
            self.note(ms, events);
            then(self, ms);
        }
    }

    /// Session 5's shooter at `ms`, a begin of `counter` and its shot from `origin` along +x.
    fn shoot(&mut self, ms: u64, counter: i64, origin: [f32; 3]) {
        let path = SHOOTER.into();
        let begin = AbilityInput::Begin {
            item: 77,
            counter,
            path,
            hit: ShotHit::Full,
        };
        let direction = [1.0, 0.0, 0.0];
        let shot = AbilityInput::Shot {
            counter,
            origin,
            direction,
        };
        for (ms, input) in [(ms, begin), (ms + 10, shot)] {
            let (who, now) = (SessionId(5), self.at(ms));
            let events = self.registry.ability_input(who, input, now);
            self.note(ms, events);
        }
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

/// The fixture content, the made-up shooter and prefabs, the firefly's bullet and the chest's
/// prefab (MaxHealth 3).
fn content() -> Arc<WorldContent> {
    let base = crate::common::content();
    let chest = Prefab {
        path: prefab_key(base.data.prop_prefab(Prop::Chest(Biome::Sea))),
        stats: Some(vec![0.0, 0.0, 3.0]),
        ..Prefab::default()
    };
    let sphere = Some(MeleeShape::Sphere { radius: 0.25 });
    let bullet = projectile(BULLET, sphere, hit(100, BURN), 0.0);
    // It falls at 24 blocks/s²; where it lands its impact is the blast, which takes the caster's
    // whole sheet (it holds no 0x0E) though the spawner names two stats.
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
        trove_world::mobs::firefly_bullet(),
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
            ..Projectile::default()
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
