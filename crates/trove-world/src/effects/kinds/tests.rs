//! Step 5's kinds on made-up prefabs built through trove-content's structs, in a hub of the
//! registry with made-up players and mobs (docs/abilities-plan.md step 5): the stun on mobs and
//! players, a root, the damage over time's start hit, ticks and end hit, damage type 4, the hits
//! that take nothing, a player's hit window, and the shield on every hit path. Every number is
//! made up.

use crate::data::Data;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::{
    Applies, BlockPalette, ClassGear, ClassInfo, DamageInfo, DamageOverTime, DamageParameters,
    Effect as Component, EffectBase, EffectDetail, Filter, Finder, FuelDef, FuelDefs, FuelMode,
    FuelTiers, HitOverride, MeleeShape, Modifier, PaletteEntry, Prefab, Prefabs, Pulse, Shield,
    SpawnPrefabs, StatEffect, Stun, Trigger, prefab_key,
};
use trove_store::{Actor, Store, WorldId};

use crate::combat::{HitForm, HitKind};
use crate::effects::dot::DotPart;
use crate::effects::{Application, EffectMap, EffectStore, Outcome, SpawnRequest, Via};
use crate::events::{EntityId, EntityIds, GrownHit, Outgoing, SessionId, WorldEvent};
use crate::instance::{Hit, Instance, Rolls};
use crate::mobs::sheet::MobModifier;
use crate::mobs::{MobAttack, MobSeed, firefly_attack, firefly_bullet};
use crate::progress::Progress;
use crate::registry::Registry;
use crate::stats::{MAX_HEALTH, op};
use crate::{
    BlockCatalog, ClassCatalog, EngineMelee, FlatWorlds, PlayerSeed, Position, RegistryOptions,
    Rotation, Strike, WorldContent,
};

/// The built-in data's chase speed (data/mobs.yaml's stat 8 x 0.1).
fn chase_speed() -> f32 {
    Data::builtin().tuning().ai.chase_speed()
}

// ----- made-up prefabs -----

const STUN: &str = "abilities/test/stun";
const LONG_STUN: &str = "abilities/test/long_stun";
const ROOT: &str = "abilities/test/root";
const DOT: &str = "abilities/test/burn";
const BOOST: &str = "abilities/test/boost";
const WARD: &str = "abilities/test/ward";
const WEAKEN: &str = "abilities/test/weaken";
const MARK: &str = "abilities/test/mark";
const BUFFED: &str = "abilities/test/buffed";
const BUFFED_TIERS: &str = "abilities/test/buffed_tiers";
const THIRD: &str = "abilities/test/third";
/// The fuel type the buffed swing's tiers follow and its hit spends.
const POOL: u32 = 9;

/// A base of `duration` seconds, every other field at its default.
fn base(duration: f32) -> EffectBase {
    EffectBase {
        world_check: true,
        duration,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    }
}

fn prefab(path: &str, component: u64, base: EffectBase, detail: EffectDetail) -> Prefab {
    // A bare one shows a particle effect (0x2C), so that it is told.
    let shown = (component == 0x1D2).then_some(0x2C);
    Prefab {
        path: prefab_key(path),
        components: [component].into_iter().chain(shown).collect(),
        effect: Some(Component {
            component,
            base,
            detail,
        }),
        ..Prefab::default()
    }
}

/// A stun (0x1E4) of `duration`, × `player_factor` on a player.
fn stun(path: &str, duration: f32, player_factor: f32) -> Prefab {
    prefab(
        path,
        0x1E4,
        EffectBase {
            player_factor,
            ..base(duration)
        },
        EffectDetail::Stun(Stun {
            freezes_animation: true,
            field_3: false,
        }),
    )
}

fn modifier(stat: i64, op: i64, amount: f32, label: &str) -> Modifier {
    Modifier {
        stat,
        op,
        amount,
        label: label.to_owned(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// A stat effect (0x110) of `duration` with `modifiers`, the effect their source.
fn stats(path: &str, duration: f32, modifiers: Vec<Modifier>) -> Prefab {
    prefab(
        path,
        0x110,
        base(duration),
        EffectDetail::Stats(StatEffect {
            modifiers,
            holder_is_source: false,
        }),
    )
}

/// A root: MovementSpeed × 0 for `duration`.
fn root(path: &str, duration: f32) -> Prefab {
    stats(
        path,
        duration,
        vec![modifier(8, op::MULTIPLY, 0.0, "testroot")],
    )
}

/// A hit of `flat` + `factor` × the stat of `damage_type`, putting `on_hit` on its target.
fn hit(flat: i64, damage_type: i64, factor: f32, on_hit: &str) -> DamageParameters {
    DamageParameters {
        hit: DamageInfo {
            flat,
            damage_type,
            factor,
            ..DamageInfo::DEFAULT
        },
        on_hit: if on_hit.is_empty() {
            String::new()
        } else {
            prefab_key(on_hit)
        },
        second_effect: String::new(),
    }
}

/// A damage over time (0x138) of `duration` ticking every `interval`.
fn dot(
    path: &str,
    duration: f32,
    interval: f64,
    start: DamageParameters,
    tick: DamageParameters,
    end: DamageParameters,
) -> Prefab {
    prefab(
        path,
        0x138,
        base(duration),
        EffectDetail::Damage(Box::new(DamageOverTime {
            start,
            end,
            tick,
            interval,
            modifiers: Vec::new(),
            growth: 0.0,
            pvp_only: false,
        })),
    )
}

/// A shield that clamps every hit of at least `threshold` of the holder's maximum to nothing,
/// counting `uses` (negative: no limit), going after them when `consumed`.
fn shield(uses: i64, threshold: f32, consumed: bool) -> Shield {
    Shield {
        uses,
        threshold,
        field_6: String::new(),
        field_7: -1.0,
        consumed,
        field_11: false,
        clamp_min: 0.0,
        clamp_max: 0.0,
        min_distance: 0,
        max_distance: 0,
    }
}

/// A stat effect with a shield (0x106) of `duration`: `mods` and `shield`.
fn ward(path: &str, duration: f32, mods: Vec<Modifier>, shield: Shield) -> Prefab {
    prefab(
        path,
        0x106,
        base(duration),
        EffectDetail::Shield {
            stats: StatEffect {
                modifiers: mods,
                holder_is_source: false,
            },
            shield,
        },
    )
}

/// The ward's halving: IncomingDamageMod (stat 11) Add −0.5.
fn halving() -> Vec<Modifier> {
    vec![modifier(11, op::ADD, -0.5, "testward")]
}

/// A hit of `flat` alone.
fn flat(flat: i64) -> DamageInfo {
    DamageInfo {
        flat,
        damage_type: -1,
        ..DamageInfo::DEFAULT
    }
}

// ----- the rig -----

/// The made-up players' stats: physical damage 100, spell damage 200, maximum health 10,000.
const PHYSICAL: f32 = 100.0;
const SPELL: f32 = 200.0;
const PLAYER_HEALTH: f64 = 10_000.0;

/// A hub with the effects `prefabs` and the firefly's bullet, its one class preferring
/// `preferred` (f18).
struct Rig {
    store: Store,
    registry: Registry,
    world: WorldId,
    t0: Instant,
}

impl Rig {
    fn new(prefabs: impl IntoIterator<Item = Prefab>, preferred: Option<i64>) -> Self {
        let mut store = Store::open_in_memory().unwrap();
        // The integration tests' palette: a plaza block mobs fall through and stone they stand
        // on.
        let paths = [
            "placeable/block/color/blue_01",
            "placeable/block/color/red_01",
            "placeable/block/glass/black_01",
            "placeable/block/textured/stone_01",
        ];
        let palette = BlockPalette {
            entries: (0u32..)
                .zip(paths)
                .map(|(index, path)| PaletteEntry {
                    index,
                    path: path.to_owned(),
                    block_type: None,
                    flags: None,
                    value: None,
                    raw: [Some(u64::from(index) * 2), Some(0), Some(u64::from(index))],
                })
                .collect(),
        };
        let blocks = BlockCatalog::from_palette(&palette).unwrap();
        let knight = ClassInfo {
            id: "knight".into(),
            display_key: None,
            display_name: None,
            is_variant: false,
        };
        let gear = BTreeMap::from([(
            "knight".to_owned(),
            ClassGear {
                preferred_damage_type: preferred,
                ..ClassGear::default()
            },
        )]);
        let pool = FuelDef {
            max: 100.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        let content = Arc::new(
            WorldContent::new(blocks, ClassCatalog::from_classes(&[knight]).unwrap())
                .with_prefabs(Prefabs::from_prefabs(
                    prefabs.into_iter().chain([firefly_bullet()]),
                ))
                .with_class_gear(gear)
                .with_fuels(FuelDefs::from_defs([(POOL, pool)])),
        );
        let mut factory = FlatWorlds::new(&content.blocks).unwrap();
        factory.hub.terrain.centre = [0, 0];
        factory.hub.terrain.surface_y = crate::provisional::FLAT_SURFACE_Y;
        let mut registry = Registry::new(
            content,
            Box::new(factory),
            RegistryOptions::default(),
            EntityIds::new(1),
        );
        let world = registry.ensure_hub(&mut store).unwrap();
        Self {
            store,
            registry,
            world,
            t0: Instant::now(),
        }
    }

    /// The player of `session`, a made-up account with the made-up stats, in the hub: its
    /// entity.
    fn join(&mut self, session: u64) -> EntityId {
        self.join_seeded(session, |seed| seed)
    }

    /// [`Rig::join`] with the seed as `seeded` makes it.
    fn join_seeded(
        &mut self,
        session: u64,
        seeded: impl FnOnce(PlayerSeed) -> PlayerSeed,
    ) -> EntityId {
        let admin = Actor::Admin { uid: 1000, pid: 1 };
        let account = self
            .store
            .accounts()
            .allow(admin, &format!("test-glyph-{session:04}"), Some("Tester"))
            .unwrap()
            .id;
        let mut seed = PlayerSeed::new(account);
        seed.base_stats[crate::combat::PHYSICAL_DAMAGE] = PHYSICAL;
        seed.base_stats[crate::combat::SPELL_DAMAGE] = SPELL;
        seed.base_stats[MAX_HEALTH] = PLAYER_HEALTH as f32;
        self.registry
            .join_hub(&mut self.store, SessionId(session), seeded(seed))
            .unwrap();
        self.registry.player(SessionId(session)).unwrap().entity
    }

    /// `count` mobs of `seed` beside `session`'s player, born at the rig's start.
    fn mobs(&mut self, session: u64, seed: MobSeed, count: usize) -> Vec<EntityId> {
        self.registry
            .spawn_mobs(SessionId(session), seed, count, self.t0)
            .unwrap()
            .mobs
            .iter()
            .map(|mob| mob.entity)
            .collect()
    }

    /// One melee mob of `health` beside `session`'s player.
    fn mob(&mut self, session: u64, health: f64) -> EntityId {
        self.mobs(session, MobSeed::new("testmob", Data::builtin(), health), 1)[0]
    }

    /// One shooting mob beside `session`'s player.
    fn fly(&mut self, session: u64) -> EntityId {
        let seed = MobSeed::new("testfly", Data::builtin(), 1e9)
            .with_attack(MobAttack::Ranged(firefly_attack()));
        self.mobs(session, seed, 1)[0]
    }

    fn at(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    fn instance(&mut self) -> &mut Instance {
        self.registry.instance_mut(self.world).unwrap()
    }

    fn view(&self) -> &Instance {
        self.registry.instance(self.world).unwrap()
    }

    fn effects(&self) -> &EffectStore {
        self.view().effects()
    }

    fn apply(
        &mut self,
        holder: EntityId,
        caster: EntityId,
        prefab: &str,
        via: Via,
        ms: u64,
    ) -> Application {
        let now = self.at(ms);
        self.instance()
            .sim
            .apply((holder, caster, None), prefab, via, now)
    }

    /// The registry's ticks after `from` up to `to`, on the 40 ms grid from the rig's start: each
    /// event with its tick's time.
    fn run(&mut self, from: u64, to: u64) -> Vec<(u64, Outgoing)> {
        let mut events = Vec::new();
        let mut ms = (from / 40 + 1) * 40;
        while ms <= to {
            let now = self.at(ms);
            events.extend(self.registry.tick(now).into_iter().map(|out| (ms, out)));
            ms += 40;
        }
        events
    }

    /// `session`'s player steps by `dx` and `dz` from where it stands.
    fn step(&mut self, session: u64, dx: f32, dz: f32) {
        let here = self.view().player(SessionId(session)).unwrap().position;
        self.registry
            .move_player(
                SessionId(session),
                Position::new(here.x + dx, here.y, here.z + dz),
                Rotation::default(),
                [0.0; 3],
            )
            .unwrap();
    }

    /// `session`'s player stands at `x`, `z`, at its height.
    fn place(&mut self, session: u64, x: f32, z: f32) {
        let here = self.view().player(SessionId(session)).unwrap().position;
        self.registry
            .move_player(
                SessionId(session),
                Position::new(x, here.y, z),
                Rotation::default(),
                [0.0; 3],
            )
            .unwrap();
    }

    fn pvp(&mut self) {
        let admin = Actor::Admin { uid: 1000, pid: 1 };
        self.registry
            .set_pvp(&mut self.store, admin, self.world, true, None)
            .unwrap();
    }

    fn strike(
        &mut self,
        session: u64,
        strike: Strike,
        damage: DamageInfo,
        ms: u64,
    ) -> Vec<Outgoing> {
        let now = self.at(ms);
        self.registry
            .strike(SessionId(session), strike, Some(&damage), now, &|_| true)
            .unwrap()
            .events
    }

    fn movement_factor(&self, mob: EntityId) -> f32 {
        self.view().mob_sheet(mob).unwrap().movement_factor()
    }
}

/// The events of `events` to `session`.
fn to(events: &[Outgoing], session: u64) -> Vec<&WorldEvent> {
    events
        .iter()
        .filter(|out| out.to == SessionId(session))
        .map(|out| &out.event)
        .collect()
}

/// The timed events of `events` to `session`.
fn timed(events: &[(u64, Outgoing)], session: u64) -> Vec<(u64, &WorldEvent)> {
    events
        .iter()
        .filter(|(_, out)| out.to == SessionId(session))
        .map(|(ms, out)| (*ms, &out.event))
        .collect()
}

fn added(outcome: Option<&Outcome>) -> EntityId {
    match outcome {
        Some(Outcome::Added(id)) => *id,
        other => panic!("not added: {other:?}"),
    }
}

/// How many swings `mob` made in `events` to session 1.
fn swings(events: &[(u64, Outgoing)], mob: EntityId) -> usize {
    timed(events, 1)
        .into_iter()
        .filter(|(_, event)| matches!(event, WorldEvent::MobAttack { mob: who, .. } if *who == mob))
        .count()
}

/// How many bullets `mob` shot in `events` to session 1.
fn shots(events: &[(u64, Outgoing)], mob: EntityId) -> usize {
    timed(events, 1)
        .into_iter()
        .filter(
            |(_, event)| matches!(event, WorldEvent::BulletFired { owner, .. } if *owner == mob),
        )
        .count()
}

/// The velocities `mob` was told to move at in `events` to session 1.
fn moves(events: &[(u64, Outgoing)], mob: EntityId) -> Vec<[f32; 3]> {
    timed(events, 1)
        .into_iter()
        .filter_map(|(_, event)| match event {
            WorldEvent::MobMoved {
                mob: who, velocity, ..
            } if *who == mob => Some(*velocity),
            _ => None,
        })
        .collect()
}

/// The position and velocity of `mob`'s last move in `events` to session 1.
fn last_move(events: &[(u64, Outgoing)], mob: EntityId) -> Option<([f32; 3], [f32; 3])> {
    timed(events, 1)
        .into_iter()
        .rev()
        .find_map(|(_, event)| match event {
            WorldEvent::MobMoved {
                mob: who,
                position,
                velocity,
                ..
            } if *who == mob => Some((*position, *velocity)),
            _ => None,
        })
}

/// The hits `attacker` made on players in `events` to session 1: victim, amount, form.
fn hurts(events: &[(u64, Outgoing)], attacker: EntityId) -> Vec<(EntityId, f64, HitForm)> {
    timed(events, 1)
        .into_iter()
        .filter_map(|(_, event)| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker: who,
                amount,
                form,
                ..
            } if *who == attacker => Some((*victim, *amount, *form)),
            _ => None,
        })
        .collect()
}

/// The hits on `mob` in `events` to `session`: when, amount, form, kind.
fn mob_hits(
    events: &[(u64, Outgoing)],
    session: u64,
    mob: EntityId,
) -> Vec<(u64, f64, HitForm, HitKind)> {
    timed(events, session)
        .into_iter()
        .filter_map(|(ms, event)| match event {
            WorldEvent::MobHit {
                mob: hit,
                amount,
                form,
                kind,
                ..
            } if *hit == mob => Some((ms, *amount, *form, *kind)),
            _ => None,
        })
        .collect()
}

/// The hits that took nothing in `events` to `session`: when, attacker, target.
fn nothing(events: &[(u64, Outgoing)], session: u64) -> Vec<(u64, EntityId, EntityId)> {
    timed(events, session)
        .into_iter()
        .filter_map(|(ms, event)| match event {
            WorldEvent::NothingDealt { attacker, target } => Some((ms, *attacker, *target)),
            _ => None,
        })
        .collect()
}

/// `events` as they come at one moment, timed with it.
fn now(events: Vec<Outgoing>, ms: u64) -> Vec<(u64, Outgoing)> {
    events.into_iter().map(|out| (ms, out)).collect()
}

const EFFECT: HitForm = HitForm::Effect {
    names_holder: false,
    flags: 1,
};

// ----- the stun -----

#[test]
fn a_stunned_mob_neither_moves_nor_swings_for_its_duration_and_then_does_again() {
    let mut rig = Rig::new([stun(STUN, 2.0, 1.0)], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    // It wakes, runs to Alice and swings at her.
    let before = rig.run(0, 3_000);
    assert!(swings(&before, mob) > 0);
    rig.apply(mob, alice, STUN, Via::Hit, 3_000);
    // Alice circles it within its reach where it stands swinging at her: a mob that was only
    // rooted would turn to her and swing.
    let ([x, _, z], velocity) = last_move(&before, mob).expect("a MobMoved before the stun");
    assert_eq!(velocity, [0.0; 3]);
    let mut during = Vec::new();
    for (step, ms) in (3_000..5_000).step_by(200).enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let angle = step as f32 * std::f32::consts::FRAC_PI_2;
        rig.place(1, x + 1.2 * angle.cos(), z + 1.2 * angle.sin());
        during.extend(rig.run(ms, ms + 200));
    }
    assert_eq!(swings(&during, mob), 0, "{during:?}");
    assert!(hurts(&during, mob).is_empty());
    assert!(
        moves(&during, mob)
            .iter()
            .all(|velocity| *velocity == [0.0; 3]),
        "{:?}",
        moves(&during, mob)
    );
    assert!(moves(&during, mob).len() <= 1);
    assert!(!timed(&during, 1).iter().any(|(_, event)| matches!(
        event,
        WorldEvent::MobTurned { mob: who, .. } | WorldEvent::MobPosition { mob: who, .. }
            | WorldEvent::MobState { mob: who, .. } if *who == mob
    )));
    // The stun ends at the first tick past 5 s, and Alice steps away: the mob runs after her and
    // swings again.
    rig.step(1, -8.0, 0.0);
    let after = rig.run(5_000, 8_000);
    let running = moves(&after, mob);
    assert!(
        running
            .iter()
            .any(|velocity| (velocity[0].hypot(velocity[2]) - chase_speed()).abs() < 1e-3),
        "{running:?}"
    );
    assert!(swings(&after, mob) > 0);
}

#[test]
fn a_stunned_shooter_shoots_nothing_for_its_duration_and_then_shoots_again() {
    let mut rig = Rig::new([stun(STUN, 3.0, 1.0)], Some(1));
    let alice = rig.join(1);
    let fly = rig.fly(1);
    let before = rig.run(0, 3_000);
    assert!(shots(&before, fly) > 0);
    rig.apply(fly, alice, STUN, Via::Hit, 3_000);
    let during = rig.run(3_000, 6_000);
    assert_eq!((shots(&during, fly), swings(&during, fly)), (0, 0));
    let after = rig.run(6_000, 10_000);
    assert!(shots(&after, fly) > 0);
}

#[test]
fn a_stun_puts_stuneffect_on_the_mobs_sheet_and_its_ai_bit_until_its_last_stun_ends() {
    let mut rig = Rig::new([stun(STUN, 1.0, 1.0), stun(LONG_STUN, 2.0, 1.0)], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(mob, alice, STUN, Via::Hit, 100);
    let id = added(applied.outcome());
    let [
        WorldEvent::EffectAdded { effect, .. },
        WorldEvent::MobSheetChanged { change, .. },
        WorldEvent::MobAiFlags {
            mob: flagged,
            flags,
        },
    ] = to(&applied.events, 2)[..]
    else {
        panic!("{:?}", applied.events);
    };
    assert_eq!((*effect, *flagged, *flags), (id, mob, 2));
    // `stuneffect`: MovementSpeed op 4 × 0, the stun its source.
    let (key, entry) = &change.added[0];
    assert_eq!(
        (
            entry.modifier.stat,
            entry.modifier.op,
            entry.modifier.amount,
            entry.modifier.label.as_str(),
            entry.source
        ),
        (8, op::MULTIPLY, 0.0, "stuneffect", id.0 as i64)
    );
    assert!(rig.effects().get(id).unwrap().state.stunned);
    assert_eq!(rig.movement_factor(mob), 0.0);
    // A second stun while the first holds sets no bit again.
    let longer = rig.apply(mob, alice, LONG_STUN, Via::Hit, 200);
    assert!(
        !to(&longer.events, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::MobAiFlags { .. }))
    );
    // A later arrival is shown the bit.
    rig.join(3);
    let shown = rig.registry.show_mobs(SessionId(3), rig.at(300)).unwrap();
    assert!(to(&shown, 3).contains(&&WorldEvent::MobAiFlags { mob, flags: 2 }));
    // The first's end takes its `stuneffect` off, not the bit, which goes with the second's.
    let first = rig.run(300, 1_200);
    let told = timed(&first, 2);
    assert!(told.iter().any(|(ms, event)| *ms == 1_120
        && matches!(event, WorldEvent::MobSheetChanged { change, .. } if change.removed == [*key])));
    assert!(
        !told
            .iter()
            .any(|(_, event)| matches!(event, WorldEvent::MobAiFlags { .. }))
    );
    let second = rig.run(1_200, 2_400);
    assert!(timed(&second, 2).contains(&(2_240, &WorldEvent::MobAiFlags { mob, flags: 0 })));
    assert_eq!(rig.movement_factor(mob), 1.0);
}

#[test]
fn a_stun_on_a_player_holds_for_its_duration_times_f7_with_stuneffect_on_its_stats() {
    let mut rig = Rig::new([stun(STUN, 2.0, 0.7)], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let applied = rig.apply(alice, alice, STUN, Via::Hit, 0);
    let id = added(applied.outcome());
    assert!(rig.effects().get(id).unwrap().state.stunned);
    let [
        WorldEvent::EffectAdded { .. },
        WorldEvent::EffectStatsChanged {
            player,
            effect,
            source,
            change,
        },
    ] = to(&applied.events, 2)[..]
    else {
        panic!("{:?}", applied.events);
    };
    assert_eq!((*player, *effect, *source), (alice, id, id));
    let stuneffect = &change.added[0].1;
    assert_eq!(
        (
            stuneffect.stat,
            stuneffect.op,
            stuneffect.amount,
            stuneffect.label.as_str()
        ),
        (8, op::MULTIPLY, 0.0, "stuneffect")
    );
    // 2 s × 0.7: held at 1.36 s, gone by 1.44 s with its mods.
    let held = rig.run(0, 1_360);
    assert!(rig.effects().get(id).is_some(), "{held:?}");
    let ended = rig.run(1_360, 1_440);
    assert!(rig.effects().get(id).is_none());
    assert!(timed(&ended, 1).iter().any(|(_, event)| matches!(
        event,
        WorldEvent::EffectStatsChanged { effect, change, .. } if *effect == id && change.removed.len() == 1
    )));
}

#[test]
fn a_rooted_mob_sends_no_mob_moved_while_rooted_and_walks_its_course_after() {
    let mut rig = Rig::new([root(ROOT, 1.0)], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    // Alice stands 11 blocks off: the mob wakes and runs after her, along −x.
    rig.step(1, -8.0, 0.0);
    let running = |velocity: &[f32; 3]| {
        velocity[0] < 0.0 && (velocity[0].hypot(velocity[2]) - chase_speed()).abs() < 1e-3
    };
    let chase = rig.run(0, 400);
    assert!(
        moves(&chase, mob).iter().any(running),
        "{:?}",
        moves(&chase, mob)
    );
    rig.apply(mob, alice, ROOT, Via::Hit, 400);
    // Rooted: one stop where it stands, and nothing more until the root's end.
    let rooted = rig.run(400, 1_400);
    assert_eq!(moves(&rooted, mob), [[0.0; 3]]);
    assert!(!timed(&rooted, 1).iter().any(|(_, event)| matches!(
        event,
        WorldEvent::MobPosition { mob: who, .. } if *who == mob
    )));
    // The root ends at the first tick past 1.4 s: it runs on the course it meant.
    let after = rig.run(1_400, 1_480);
    let [velocity] = moves(&after, mob)[..] else {
        panic!("{:?}", moves(&after, mob));
    };
    assert!(running(&velocity), "{velocity:?}");
}

// ----- the damage over time -----

#[test]
fn a_damage_over_time_gives_its_start_hit_its_ticks_on_its_grid_and_its_end() {
    let burn = dot(
        DOT,
        3.5,
        0.5,
        hit(10, 1, 1.0, STUN),
        hit(0, 4, 0.5, ""),
        hit(0, 4, 0.0, ""),
    );
    let mut rig = Rig::new([burn, stun(STUN, 1.0, 1.0)], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(mob, alice, DOT, Via::Applier, 20);
    let id = added(applied.outcome());
    let told = to(&applied.events, 2);
    // Its add carries its first tick, the start + s1.f5.
    assert!(matches!(
        told[0],
        WorldEvent::EffectAdded { effect, map: EffectMap::F1, next_tick: Some(next), .. }
            if *effect == id && *next == rig.at(520)
    ));
    // The start hit in the effect form, 10 + 1.0 × spell damage, then the stun its f16 puts in
    // map f0.
    let start = now(applied.events.clone(), 20);
    assert_eq!(
        mob_hits(&start, 2, mob),
        [(20, 210.0, EFFECT, HitKind::Ability)]
    );
    assert!(told.iter().any(|event| matches!(
        event,
        WorldEvent::EffectAdded { prefab, map: EffectMap::F0, .. } if *prefab == prefab_key(STUN)
    )));
    assert!(told.contains(&&WorldEvent::MobAiFlags { mob, flags: 2 }));
    // The ticks, type 4 resolved to spell damage, 0.5 × 200, on the grid from 20 ms: each at the
    // first tick at or past its point, a late one (1.04 s for 1.02 s) moving none after it, and
    // none on the point of its end.
    let later = rig.run(20, 4_000);
    let ticks: Vec<(u64, f64)> = mob_hits(&later, 2, mob)
        .into_iter()
        .map(|(ms, amount, form, kind)| {
            assert_eq!((form, kind), (EFFECT, HitKind::Ability));
            (ms, amount)
        })
        .collect();
    assert_eq!(
        ticks,
        [520, 1_040, 1_520, 2_040, 2_520, 3_040].map(|ms| (ms, 100.0))
    );
    // The end at the first tick past 3.52 s: its hit takes nothing, which tells Alice alone.
    assert_eq!(nothing(&later, 1), [(3_560, alice, mob)]);
    assert!(nothing(&later, 2).is_empty());
    assert!(timed(&later, 2).iter().any(|(ms, event)| *ms == 3_560
        && matches!(event, WorldEvent::EffectRemoved { effect, .. } if *effect == id)));
}

#[test]
fn a_damage_over_times_ticks_read_its_casters_stats_as_they_are_at_each_tick() {
    let burn = dot(
        DOT,
        5.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(0, 4, 0.5, ""),
        hit(0, -1, 0.0, ""),
    );
    let boost = stats(BOOST, 10.0, vec![modifier(1, op::ADD, 100.0, "testboost")]);
    let mut rig = Rig::new([burn, boost], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    rig.apply(mob, alice, DOT, Via::Applier, 0);
    let before = rig.run(0, 1_100);
    let amounts = |events: &[(u64, Outgoing)]| -> Vec<f64> {
        mob_hits(events, 1, mob)
            .into_iter()
            .map(|(_, amount, ..)| amount)
            .collect()
    };
    assert_eq!(amounts(&before), [100.0, 100.0]);
    // Alice's spell damage rises by 100: the next ticks take 0.5 × 300.
    rig.apply(alice, alice, BOOST, Via::Applier, 1_100);
    let after = rig.run(1_100, 2_100);
    assert_eq!(amounts(&after), [150.0, 150.0]);
}

#[test]
fn a_damage_over_times_end_hit_is_skipped_when_its_holder_died() {
    let burn = dot(
        DOT,
        2.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(400, -1, 0.0, ""),
        hit(7, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    let frail = rig.mob(1, 1_000.0);
    let whole = rig.mob(1, 1e9);
    rig.apply(frail, alice, DOT, Via::Applier, 20);
    rig.apply(whole, alice, DOT, Via::Applier, 20);
    let events = rig.run(20, 3_000);
    let amounts = |mob| -> Vec<(u64, f64)> {
        mob_hits(&events, 1, mob)
            .into_iter()
            .map(|(ms, amount, ..)| (ms, amount))
            .collect()
    };
    // The living holder's end hit lands at the first tick past its end, 2.02 s.
    assert_eq!(
        amounts(whole),
        [(520, 400.0), (1_040, 400.0), (1_520, 400.0), (2_040, 7.0)]
    );
    // The third tick kills the frail one, whose end gives no hit; its caster gains the kill.
    assert_eq!(
        amounts(frail),
        [(520, 400.0), (1_040, 400.0), (1_520, 400.0)]
    );
    assert!(timed(&events, 1).iter().any(|(ms, event)| *ms == 1_520
        && matches!(event, WorldEvent::ExperienceGained { player, .. } if *player == alice)));
}

#[test]
fn a_damage_over_times_kill_that_levels_its_caster_up_restats_it_in_the_same_tick() {
    let burn = dot(
        DOT,
        2.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(400, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    // Alice's class 2 short of level 2 (20 takes level 1 to 2): one kill takes it up.
    let class = rig.registry.content().classes.iter().next().unwrap().id;
    let alice = rig.join_seeded(1, |seed| {
        seed.with_progress([(class, Progress::at(1, 18))].into_iter().collect())
    });
    let frail = rig.mob(1, 1_000.0);
    rig.apply(frail, alice, DOT, Via::Applier, 20);
    let before = rig.registry.power_rank(SessionId(1)).unwrap();
    let events = rig.run(20, 2_000);
    // The third tick kills it at 1.52 s; in that same tick the level up's restat follows the
    // kill's experience: the class's records, then the power rank, 15 a level.
    let killed: Vec<&WorldEvent> = timed(&events, 1)
        .into_iter()
        .filter(|(ms, _)| *ms == 1_520)
        .map(|(_, event)| event)
        .collect();
    let gained = killed
        .iter()
        .position(|event| {
            matches!(event, WorldEvent::ExperienceGained { player, levels: 1, .. } if *player == alice)
        })
        .expect("the kill's level up");
    let restat = killed
        .iter()
        .position(
            |event| matches!(event, WorldEvent::StatsChanged { player, .. } if *player == alice),
        )
        .expect("the level up's restat");
    assert!(gained < restat);
    let after = rig.registry.power_rank(SessionId(1)).unwrap();
    assert_eq!(after, before + 15);
    assert_eq!(
        killed.last(),
        Some(&&WorldEvent::PowerRankChanged {
            player: alice,
            power_rank: after
        })
    );
}

#[test]
fn with_deaths_off_an_effects_hit_knocks_its_player_out_between_ticks_and_in_a_world_opened_after()
{
    let burn = || {
        dot(
            DOT,
            2.0,
            0.5,
            hit(1_000_000, -1, 0.0, ""),
            hit(0, -1, 0.0, ""),
            hit(0, -1, 0.0, ""),
        )
    };
    let knocked_out = |rig: &mut Rig| {
        let alice = rig.join(1);
        let bob = rig.join(2);
        let carol = rig.join(3);
        // The first start hit is saved, the second, past its hit window, knocks him out.
        rig.apply(bob, carol, DOT, Via::Applier, 10);
        let applied = now(rig.apply(bob, alice, DOT, Via::Applier, 310).events, 310);
        let told = timed(&applied, 2);
        assert!(
            told.iter().any(|(_, event)| matches!(
                event,
                WorldEvent::PlayerHurt { victim, .. } if *victim == bob
            )),
            "{told:?}"
        );
        assert!(told.iter().any(
            |(_, event)| matches!(event, WorldEvent::Knockout { victim, .. } if *victim == bob)
        ));
        assert!(!rig.registry.is_dead(SessionId(2)));
    };
    // Switched off while the hub is open, with no tick since: the start hit at the apply reads it.
    let mut rig = Rig::new([burn()], Some(1));
    rig.registry.set_player_death(false);
    knocked_out(&mut rig);
    // Switched off before the hub opens again: the new instance takes it.
    let mut rig = Rig::new([burn()], Some(1));
    rig.registry.set_player_death(false);
    assert!(rig.registry.unload(&mut rig.store, rig.world).unwrap());
    rig.registry.load(&mut rig.store, rig.world).unwrap();
    knocked_out(&mut rig);
    // With deaths on, the same second hit kills.
    let mut rig = Rig::new([burn()], Some(1));
    let alice = rig.join(1);
    let bob = rig.join(2);
    let carol = rig.join(3);
    rig.apply(bob, carol, DOT, Via::Applier, 10);
    rig.apply(bob, alice, DOT, Via::Applier, 310);
    assert!(rig.registry.is_dead(SessionId(2)));
}

#[test]
fn a_dead_players_damage_over_time_ends_with_no_end_hit_waiting_and_a_living_ones_with_one() {
    let burn = dot(
        DOT,
        5.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
        hit(7, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    let bob = rig.join(2);
    let carol = rig.join(3);
    rig.pvp();
    rig.apply(bob, alice, DOT, Via::Applier, 0);
    let carols = added(rig.apply(carol, alice, DOT, Via::Applier, 0).outcome());
    // Carol steps out of reach; Alice's second strike, past the first's hit window, kills Bob,
    // her first being saved.
    rig.step(3, 20.0, 0.0);
    rig.strike(1, Strike::Ability, flat(1_000_000), 50);
    let killed = rig.strike(1, Strike::Ability, flat(1_000_000), 350);
    assert!(
        to(&killed, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::PlayerDied { victim, .. } if *victim == bob))
    );
    assert!(rig.effects().hits.is_empty());
    // His ends with the dead's, told, and leaves no end hit waiting.
    let soon = rig.at(380);
    let ended = rig.instance().sim.tick_effects(soon);
    assert!(
        to(&ended, 1).iter().any(
            |event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == bob)
        )
    );
    assert!(rig.effects().hits.is_empty());
    // Carol's, at its expiry, leaves hers, after the nine ticks of its grid it still owed (no
    // tick of the damage over time ran in between).
    let expiry = rig.at(5_040);
    rig.instance().sim.tick_effects(expiry);
    let waiting: Vec<(DotPart, EntityId, EntityId)> = rig
        .effects()
        .hits
        .iter()
        .map(|hit| (hit.part, hit.holder, hit.effect))
        .collect();
    let mut owed = vec![(DotPart::Tick, carol, carols); 9];
    owed.push((DotPart::End, carol, carols));
    assert_eq!(waiting, owed);
}

#[test]
fn a_damage_over_time_that_expires_after_a_stall_gives_the_ticks_it_owed_before_its_end() {
    let burn = dot(
        DOT,
        3.5,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(100, -1, 0.0, ""),
        hit(7, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    rig.apply(mob, alice, DOT, Via::Applier, 0);
    let amounts = |events: Vec<Outgoing>, ms| -> Vec<f64> {
        mob_hits(&now(events, ms), 1, mob)
            .into_iter()
            .map(|(_, amount, ..)| amount)
            .collect()
    };
    // Ticks at 2.99 s and, after a stall, at 3.6 s, past the end at 3.5 s: the point at 3.0 s
    // still lands, before the end hit.
    let early = rig.registry.tick(rig.at(2_990));
    assert_eq!(amounts(early, 2_990), [100.0; 5]);
    let late = rig.registry.tick(rig.at(3_600));
    assert_eq!(amounts(late, 3_600), [100.0, 7.0]);
}

#[test]
fn the_spawns_an_effect_hits_f16_asks_for_go_out_with_its_landing() {
    const BLAST: &str = "abilities/test/spawner";
    let spawner = prefab(
        BLAST,
        0x11A,
        base(-1.0),
        EffectDetail::Spawn(SpawnPrefabs {
            spawn_type: 0,
            rank: 0,
            place: "Basic".to_owned(),
            random: None,
            ring: None,
            prefabs: vec![prefab_key("abilities/test/blast")],
            stats: vec![1],
            field_14: Vec::new(),
            flags: [true, true, true, false, false, false],
            ..SpawnPrefabs::default()
        }),
    );
    let burn = dot(
        DOT,
        1.0,
        0.5,
        hit(10, -1, 0.0, BLAST),
        hit(10, -1, 0.0, BLAST),
        hit(0, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn, spawner], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    // The start hit's, in the apply's spawns.
    let applied = rig.apply(mob, alice, DOT, Via::Applier, 0);
    let spawned = |spawns: &[SpawnRequest]| -> Vec<(String, EntityId, EntityId)> {
        spawns
            .iter()
            .map(|spawn| (spawn.prefab.clone(), spawn.holder, spawn.caster))
            .collect()
    };
    assert_eq!(spawned(&applied.spawns), [(prefab_key(BLAST), mob, alice)]);
    // A tick's, in the tick's landing.
    let soon = rig.at(520);
    let landed = rig.instance().sim.tick_damage(soon);
    assert_eq!(spawned(&landed.spawns), [(prefab_key(BLAST), mob, alice)]);
}

/// The Solarion's step SO13: Alice's damage over time with s1.f8 MovementSpeed ×0.5 and s1.f11
/// 0.1 on a mob puts the slow on its sheet, told to Bob, until its end takes it off; its tick of
/// 10 grows to 11 at a refresh, told in the refresh's patch.
#[test]
fn a_players_damage_over_time_slows_its_holder_while_held_and_grows_at_each_refresh() {
    let mut burn = dot(
        DOT,
        2.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(10, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
    );
    let Some(EffectDetail::Damage(damage)) = burn.effect.as_mut().map(|e| &mut e.detail) else {
        unreachable!("a damage over time");
    };
    damage.modifiers = vec![modifier(8, op::MULTIPLY, 0.5, "testslow")];
    damage.growth = 0.1;
    // Refreshable (f6), as a refresh needs since gaps step G4.
    burn.refreshes.refreshable = true;
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(mob, alice, DOT, Via::Applier, 20);
    let id = added(applied.outcome());
    let slowed = to(&applied.events, 2).into_iter().any(|event| match event {
        WorldEvent::MobSheetChanged { mob: who, change } => {
            let slow = |(_, entry): &(u64, MobModifier)| {
                let modifier = &entry.modifier;
                (modifier.stat, modifier.op, modifier.amount) == (8, op::MULTIPLY, 0.5)
            };
            *who == mob && change.added.iter().any(slow)
        }
        _ => false,
    });
    assert!(slowed, "{:?}", applied.events);
    let mut events = rig.run(20, 1_100);
    let refreshed = rig.apply(mob, alice, DOT, Via::Applier, 1_100);
    assert_eq!(refreshed.outcome(), Some(&Outcome::Refreshed(id)));
    let grown = vec![GrownHit {
        hit: 3,
        factor: None,
        flat: Some(11),
    }];
    assert!(to(&refreshed.events, 2).iter().any(|event| matches!(
        event,
        WorldEvent::EffectRefreshed { effect, grown: told, .. } if *effect == id && *told == grown
    )));
    events.extend(rig.run(1_100, 3_200));
    let ticks: Vec<(u64, f64)> = (mob_hits(&events, 2, mob).into_iter())
        .map(|(ms, amount, ..)| (ms, amount))
        .collect();
    let want = [(520, 10.0), (1_040, 10.0)]
        .into_iter()
        .chain([1_520, 2_040, 2_520, 3_040].map(|ms| (ms, 11.0)));
    assert!(ticks.iter().copied().eq(want), "{ticks:?}");
    // Its end at the first tick past 3.1 s takes the slow off.
    let ended = timed(&events, 2).into_iter().any(|(ms, event)| {
        ms == 3_120
            && matches!(event, WorldEvent::MobSheetChanged { mob: who, change }
                if *who == mob && !change.removed.is_empty())
    });
    assert!(ended, "{events:?}");
}

#[test]
fn a_missing_casters_damage_over_time_ticks_no_more() {
    let burn = dot(
        DOT,
        3.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(100, -1, 0.0, ""),
        hit(7, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let id = added(rig.apply(mob, alice, DOT, Via::Applier, 20).outcome());
    let before = rig.run(20, 1_100);
    assert_eq!(mob_hits(&before, 2, mob).len(), 2);
    // Alice leaves: at the next point of its grid the ticks stop for good.
    rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    let left = rig.run(1_100, 1_600);
    assert!(mob_hits(&left, 2, mob).is_empty(), "{left:?}");
    assert_eq!(rig.effects().get(id).unwrap().state.next_tick, None);
    // The effect ends at its time, its end giving no hit.
    let after = rig.run(1_600, 3_200);
    assert!(mob_hits(&after, 2, mob).is_empty(), "{after:?}");
    assert!(timed(&after, 2).iter().any(|(ms, event)| *ms == 3_040
        && matches!(event, WorldEvent::EffectRemoved { effect, .. } if *effect == id)));
}

#[test]
fn an_effects_hit_on_its_own_caster_names_its_attacker() {
    let burn = dot(
        DOT,
        1.0,
        0.5,
        hit(10, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    let applied = rig.apply(alice, alice, DOT, Via::Applier, 0);
    assert_eq!(
        hurts(&now(applied.events, 0), alice),
        [(
            alice,
            10.0,
            HitForm::Effect {
                names_holder: true,
                flags: 1,
            }
        )]
    );
}

// ----- damage type 4 and the hits that take nothing -----

#[test]
fn an_effects_type_4_hit_takes_its_casters_classs_type_and_from_a_mob_lands_nothing() {
    // A start hit of 10 + 1.0 × the class's stat, with the stun as its f16.
    let burn = || {
        dot(
            DOT,
            1.0,
            0.5,
            hit(10, 4, 1.0, STUN),
            hit(0, -1, 0.0, ""),
            hit(0, -1, 0.0, ""),
        )
    };
    // Spell damage, physical damage, and a class without f18 keeping type 4, which adds none.
    for (class, taken) in [
        (Some(1), 10.0 + f64::from(SPELL)),
        (Some(0), 10.0 + f64::from(PHYSICAL)),
        (None, 10.0),
    ] {
        let mut rig = Rig::new([burn(), stun(STUN, 1.0, 1.0)], class);
        let alice = rig.join(1);
        let mob = rig.mob(1, 1e9);
        let applied = rig.apply(mob, alice, DOT, Via::Applier, 0);
        assert_eq!(
            mob_hits(&now(applied.events, 0), 1, mob),
            [(0, taken, EFFECT, HitKind::Ability)],
            "{class:?}"
        );
    }
    // A mob's: nothing at all, no hit, no word to anyone and no f16.
    let mut rig = Rig::new([burn(), stun(STUN, 1.0, 1.0)], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(alice, mob, DOT, Via::Applier, 0);
    let told = now(applied.events, 0);
    assert!(hurts(&told, mob).is_empty() && nothing(&told, 1).is_empty());
    assert!(
        !rig.effects()
            .on(alice)
            .any(|effect| effect.prefab == prefab_key(STUN))
    );
}

#[test]
fn todays_type_4_strikes_and_mob_swings_keep_their_type_as_it_is() {
    // A player's type-4 strike adds no stat, whatever its class prefers: today's path.
    let preferred = DamageInfo {
        flat: 10,
        damage_type: 4,
        factor: 1.0,
        ..DamageInfo::DEFAULT
    };
    for class in [Some(1), Some(0), None] {
        let mut rig = Rig::new([], class);
        rig.join(1);
        let mob = rig.mob(1, 1e9);
        let struck = now(rig.strike(1, Strike::Ability, preferred, 10), 10);
        assert_eq!(
            mob_hits(&struck, 1, mob),
            [(10, 10.0, HitForm::Direct, HitKind::Ability)],
            "{class:?}"
        );
    }
    // A mob's type-4 swing lands as one of no type does, each in a hub of its own, so that
    // neither falls in the hit window the other opens.
    let first = |damage_type| {
        let mut rig = Rig::new([], Some(1));
        rig.join(1);
        let swing = DamageInfo {
            flat: 50,
            damage_type,
            factor: 1.0,
            ..DamageInfo::DEFAULT
        };
        let seed = MobSeed {
            swing,
            ..MobSeed::new("testmob", Data::builtin(), 1e9)
        };
        let mob = rig.mobs(1, seed, 1)[0];
        let fight = rig.run(0, 5_000);
        assert!(nothing(&fight, 1).is_empty());
        hurts(&fight, mob).first().map(|(_, amount, _)| *amount)
    };
    assert!(first(-1).is_some());
    assert_eq!(first(4), first(-1));
}

#[test]
fn todays_strike_that_takes_nothing_lands_as_a_hit_of_0_and_provokes_its_mob() {
    let mut rig = Rig::new([], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let struck = now(rig.strike(1, Strike::Ability, flat(0), 10), 10);
    for session in [1, 2] {
        assert_eq!(
            mob_hits(&struck, session, mob),
            [(10, 0.0, HitForm::Direct, HitKind::Ability)]
        );
        assert!(nothing(&struck, session).is_empty());
    }
    assert!(timed(&struck, 1).iter().any(|(_, event)| matches!(
        event,
        WorldEvent::MobHit { mob: hit, attacker, provoked: true, .. } if *hit == mob && *attacker == alice
    )));
}

#[test]
fn an_effects_hit_that_takes_nothing_tells_its_attacker_alone_and_leaves_the_mob_unprovoked() {
    let burn = dot(
        DOT,
        1.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(mob, alice, DOT, Via::Applier, 10);
    let told = now(applied.events, 10);
    assert_eq!(nothing(&told, 1), [(10, alice, mob)]);
    assert!(nothing(&told, 2).is_empty());
    assert!(mob_hits(&told, 1, mob).is_empty() && mob_hits(&told, 2, mob).is_empty());
}

#[test]
fn an_effects_hit_carries_its_flags_with_the_effect_paths_1_in_its_form() {
    let flagged = DamageParameters {
        hit: DamageInfo {
            flags: 2,
            ..flat(10)
        },
        ..hit(0, -1, 0.0, "")
    };
    let burn = dot(
        DOT,
        1.0,
        0.5,
        flagged,
        hit(0, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(mob, alice, DOT, Via::Applier, 0);
    assert_eq!(
        mob_hits(&now(applied.events, 0), 1, mob),
        [(
            0,
            10.0,
            HitForm::Effect {
                names_holder: false,
                flags: 3
            },
            HitKind::Ability
        )]
    );
}

// ----- the hit window -----

#[test]
fn a_player_takes_nothing_for_its_hit_window_after_a_hit_and_a_mob_has_none() {
    let mut rig = Rig::new([], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    // The health its target has after each of `attacker`'s blows of 100 at `times`, when told.
    let blows = |rig: &mut Rig, attacker, target, times: &[u64]| -> Vec<f64> {
        let mut after = Vec::new();
        for &ms in times {
            let now = rig.at(ms);
            let sim = &mut rig.instance().sim;
            let dealer = sim.dealer_of(attacker, None, now).unwrap();
            let blow = Hit {
                dealer,
                damage: flat(100),
                form: HitForm::Direct,
                tags: &[],
                spike: false,
            };
            let landing = sim.land(target, &blow, now, Rolls::Never).unwrap();
            after.extend(to(&landing.events, 1).into_iter().filter_map(|e| match e {
                WorldEvent::PlayerHurt { health_after, .. }
                | WorldEvent::MobHit { health_after, .. } => Some(*health_after),
                _ => None,
            }));
        }
        after
    };
    // The mob's second blow, 0.2 s on, lands in her window; a third at 0.3 s lands again.
    let hurt = blows(&mut rig, mob, alice, &[0, 200, 300]);
    let left = rig.registry.player_health(SessionId(1)).unwrap().now;
    assert!(
        hurt.len() == 2 && hurt[1] == left && left < hurt[0],
        "{hurt:?}"
    );
    // Her blows 0.04 s apart both land on the mob.
    let struck = blows(&mut rig, alice, mob, &[400, 440]);
    assert!(struck.len() == 2 && struck[1] < struck[0], "{struck:?}");
}

/// Knight step KN1. An engine-run melee's strike puts its hit's f16 on the mob it lands on, told
/// to all: a unique OutgoingDamageMod −0.5 of 3 s, refused while held, so a second strike 0.3 s on
/// adds nothing. A mob swinging its own flat 100 hits Alice for half while it holds it and whole
/// before and after; a mob of today's share alone hits as before, since the stat scales only the
/// part of a hit above its health share.
#[test]
fn a_melee_strikes_weakening_halves_a_mobs_own_numbers_while_held_and_leaves_its_share() {
    let weakening = vec![modifier(12, op::MULTIPLY_SUM, -0.5, "testweaken")];
    let mut weaken = stats(WEAKEN, 3.0, weakening);
    weaken.effect.as_mut().unwrap().base.unique = true;
    let melee = hit(1, 0, 0.0, WEAKEN);
    // A mob of `seed` beside Alice, struck at 2 s and 2.3 s: its hits on her by when, and the
    // adds and refreshes of a weakening Bob is told.
    let fight = |seed: MobSeed| {
        let mut rig = Rig::new([weaken.clone()], Some(1));
        rig.join(1);
        rig.join(2);
        let mob = rig.mobs(1, seed, 1)[0];
        let mut events = rig.run(0, 2_000);
        for (from, to) in [(2_000, 2_300), (2_300, 9_000)] {
            let own = EngineMelee {
                hit: &melee,
                slot_type: Some(17),
                tags: &[],
            };
            let blow = (Some(&melee.hit), Some(own));
            let at = rig.at(from);
            let struck =
                (rig.registry).strike_with(SessionId(1), Strike::Ability, blow, at, &|_| true);
            events.extend(now(struck.unwrap().events, from));
            events.extend(rig.run(from, to));
        }
        let hurt = timed(&events, 1)
            .into_iter()
            .filter_map(|(ms, event)| match event {
                WorldEvent::PlayerHurt {
                    attacker, amount, ..
                } if *attacker == mob => Some((ms, *amount)),
                _ => None,
            });
        let told = timed(&events, 2)
            .into_iter()
            .filter(|(_, event)| match event {
                WorldEvent::EffectAdded { holder, prefab, .. } => {
                    *holder == mob && *prefab == prefab_key(WEAKEN)
                }
                WorldEvent::EffectRefreshed { holder, .. } => *holder == mob,
                _ => false,
            });
        (hurt.collect::<Vec<_>>(), told.count())
    };
    let own = MobSeed {
        swing: flat(100),
        ..MobSeed::new("testmob", Data::builtin(), 1e9)
    };
    let (hurt, told) = fight(own);
    assert_eq!(told, 1);
    let held = |ms: &u64| (2_000..5_000).contains(ms);
    let (weakened, whole): (Vec<_>, Vec<_>) = hurt.iter().partition(|(ms, _)| held(ms));
    assert!(whole.iter().any(|(ms, _)| *ms > 5_000), "{hurt:?}");
    assert!(!weakened.is_empty() && weakened.iter().all(|(_, amount)| *amount == 50.0));
    assert!(whole.iter().all(|(_, amount)| *amount == 100.0), "{hurt:?}");
    // The share alone: 3 % of her most, whether it holds the weakening or not.
    let (hurt, told) = fight(MobSeed::new("testmob", Data::builtin(), 1e9));
    assert_eq!(told, 1);
    assert!(hurt.iter().any(|(ms, _)| held(ms)), "{hurt:?}");
    assert!(
        hurt.iter()
            .all(|(_, amount)| *amount == PLAYER_HEALTH * 0.03)
    );
}

/// Knight step KN2. Alice's fuel tiers on pool 9 put on, from 1, a never-ending hit override
/// of slot type 17: ×2 physical, no f16, spending 99 of the pool. A slot-17 swing at pool 0 deals
/// its own hit and marks both mobs; at 3 a slot-1 swing is its own, a slot-17 one that meets
/// nothing spends nothing, and the next slot-17 one deals ×2 on both mobs, marks neither and
/// spends the pool to 0 (told 3 to 0, then 0 to 0), the override taken off. A Boomeranger's 0.5 s
/// override of slot type 19 at damage type 4 deals ×4.5 + 50 at the item's own type 0.3 s after
/// its add, and the swing at 0.6 s is plain.
#[test]
fn a_hit_override_deals_its_hit_on_every_target_of_one_swing_whose_landings_spend_its_pool() {
    let over = |path: &str, slot_type, duration, hit| {
        let detail = EffectDetail::HitOverride(Box::new(HitOverride { slot_type, hit }));
        prefab(path, 0x276, base(duration), detail)
    };
    let mut buffed = hit(0, 0, 2.0, "");
    (buffed.hit.fuel_type, buffed.hit.fuel_amount) = (POOL, -99.0);
    let tiers = EffectDetail::FuelTiers(FuelTiers {
        kind: POOL,
        tiers: vec![(1.0, vec![prefab_key(BUFFED)])],
        cumulative: false,
        holds_begins: false,
        ends_tiers: true,
    });
    let prefabs = [
        over(BUFFED, 17, f32::MIN, buffed),
        over(THIRD, 19, 0.5, hit(50, 4, 4.5, "")),
        prefab(BUFFED_TIERS, 0x1CE, base(f32::MIN), tiers),
        prefab(MARK, 0x1D2, base(30.0), EffectDetail::Bare),
    ];
    let mut rig = Rig::new(prefabs, Some(1));
    let alice = rig.join(1);
    rig.join(2);
    rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1e9), 2);
    rig.apply(alice, alice, BUFFED_TIERS, Via::Applier, 0);
    rig.run(0, 2_000);
    let (marking, plain) = (hit(0, 0, 1.0, MARK), hit(0, 0, 1.0, ""));
    // A strike at `ms` of the melee `hit` of `slot_type`: what Bob is told of its hits, of the
    // pools and of effects added or refreshed (the marks).
    let swing = |rig: &mut Rig, ms: u64, slot_type: i64, hit: &DamageParameters| {
        let melee = Some(EngineMelee {
            hit,
            slot_type: Some(slot_type),
            tags: &[],
        });
        let (at, damage) = (rig.at(ms), (Some(&hit.hit), melee));
        let struck =
            (rig.registry).strike_with(SessionId(1), Strike::Ability, damage, at, &|_| true);
        let (mut amounts, mut fuel, mut marks) = (Vec::new(), Vec::new(), 0);
        for event in to(&struck.unwrap().events, 2) {
            match event {
                WorldEvent::MobHit { amount, .. } => amounts.push(*amount),
                WorldEvent::FuelChanged { old, new, .. } => fuel.push((*old, *new)),
                WorldEvent::EffectAdded { .. } | WorldEvent::EffectRefreshed { .. } => marks += 1,
                _ => {}
            }
        }
        (amounts, fuel, marks)
    };
    let own = vec![f64::from(PHYSICAL); 2];
    assert_eq!(
        swing(&mut rig, 2_000, 17, &marking),
        (own.clone(), vec![], 2)
    );
    let at = rig.at(2_040);
    (rig.instance().sim).change_fuel(alice, POOL, 3.0, at);
    assert_eq!(swing(&mut rig, 2_080, 1, &plain), (own.clone(), vec![], 0));
    let here = rig.view().player(SessionId(1)).unwrap().position;
    rig.place(1, here.x + 60.0, here.z);
    assert_eq!(swing(&mut rig, 2_120, 17, &marking), (vec![], vec![], 0));
    rig.place(1, here.x, here.z);
    let (doubled, spent) = (vec![2.0 * own[0]; 2], vec![(3.0, 0.0), (0.0, 0.0)]);
    assert_eq!(swing(&mut rig, 2_160, 17, &marking), (doubled, spent, 0));
    // The override is off: the next swing is its own.
    assert_eq!(swing(&mut rig, 2_200, 17, &plain).0, own);
    // The Boomeranger's: on at 3 s, gone 0.5 s on (put on here by an applier, where its class's
    // set wears it: the override reads held effects, however worn).
    rig.apply(alice, alice, THIRD, Via::Applier, 3_000);
    let thirds = vec![4.5 * own[0] + 50.0; 2];
    assert_eq!(swing(&mut rig, 3_300, 19, &plain).0, thirds);
    rig.run(3_000, 3_600);
    assert_eq!(swing(&mut rig, 3_600, 19, &plain).0, own);
}

/// The made-up hits-taken trigger and the tiers of its pool (knight step KN5).
const PROC: &str = "abilities/test/proc";
const FILL: &str = "abilities/test/fill";
const GLOWS: &str = "abilities/test/glows";

fn glow(tier: u32) -> String {
    format!("abilities/test/glow_{tier}")
}

/// A 0x12C at `path` putting `effect` on its holder, cast by it, its events set by `hears`.
fn trigger(path: &str, effect: &str, hears: impl FnOnce(&mut Trigger)) -> Prefab {
    let mut trigger = Trigger {
        applies: Applies {
            effect: prefab_key(effect),
            by_holder: true,
            ..Applies::default()
        },
        on_taken: false,
        on_taken_by_brain: false,
        on_dealt: false,
        on_death: false,
        on_critical: false,
        on_near_death: false,
        dead_tag: String::new(),
        on_fell: false,
        fell_unheard_effects: false,
        on_saved: false,
        on_low_victim: false,
        every: 1,
        dealt_tag: String::new(),
        blocked_tags: Vec::new(),
        on_healed: false,
        health_share: 0.0,
        on_begin: -1,
        removes_at_end: false,
        energy_at_most: None,
        energy_at_least: None,
        chance: 1.0,
        cooldown: 0.0,
        on_holder: true,
        unread: Vec::new(),
    };
    hears(&mut trigger);
    prefab(path, 0x12C, base(f32::MIN), EffectDetail::Trigger(trigger))
}

/// A 0x12C of hits taken that fills pool 9 by one at most once a second, and fuel tiers on it
/// putting on `glow_1` at 1 and `glow_2` at 2.
fn taken_fills() -> [Prefab; 5] {
    let proc = trigger(PROC, FILL, |trigger| {
        trigger.on_taken = true;
        trigger.cooldown = 1.0;
    });
    let tiers = EffectDetail::FuelTiers(FuelTiers {
        kind: POOL,
        tiers: vec![
            (1.0, vec![prefab_key(&glow(1))]),
            (2.0, vec![prefab_key(&glow(2))]),
        ],
        cumulative: false,
        holds_begins: false,
        ends_tiers: true,
    });
    let one = EffectDetail::Fuel {
        kind: POOL,
        amount: 1.0,
    };
    [
        proc,
        prefab(FILL, 0x20C, base(0.0), one),
        prefab(GLOWS, 0x1CE, base(f32::MIN), tiers),
        prefab(&glow(1), 0x1D2, base(f32::MIN), EffectDetail::Bare),
        prefab(&glow(2), 0x1D2, base(f32::MIN), EffectDetail::Bare),
    ]
}

/// Knight step KN5. Alice, at CooldownSpeed 100, wears a 0x12C of hits taken that fills pool 9 by
/// one at most once a second, and fuel tiers on it putting on `glow_1` at 1 and `glow_2` at 2. A
/// mob's hits at 0, 0.2 s (in her hit window) and 0.4 s fill it once, one at 1.1 s again, the
/// tiers following; a hit her shield takes whole and a spike's fill nothing, a trap's does.
#[test]
fn a_hit_taken_fills_a_pool_once_a_second_but_a_shielded_one_or_a_spikes() {
    let ward = ward(WARD, 0.3, Vec::new(), shield(-1, 0.0, false));
    let mut rig = Rig::new(taken_fills().into_iter().chain([ward]), Some(1));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    let mob = rig.mob(1, 1e9);
    let here = rig.view().player(SessionId(1)).unwrap().position;
    rig.place(1, here.x + 60.0, here.z);
    rig.apply(alice, alice, PROC, Via::Applier, 0);
    rig.apply(alice, alice, GLOWS, Via::Applier, 0);
    // The mob's flat 100 on Alice at `ms`, as a trap's when `trap`.
    let blow = |rig: &mut Rig, ms: u64, trap: bool| {
        let now = rig.at(ms);
        let sim = &mut rig.instance().sim;
        let mut dealer = sim.dealer_of(mob, None, now).unwrap();
        if trap {
            dealer.kind = HitKind::Trap;
        }
        let damage = flat(100);
        let (form, tags) = (HitForm::Direct, &[][..]);
        let hit = Hit {
            dealer,
            damage,
            form,
            tags,
            spike: false,
        };
        sim.land(alice, &hit, now, Rolls::Never);
    };
    let glowing = |rig: &Rig| -> Vec<String> {
        let held = rig.effects().on(alice).map(|effect| effect.prefab.clone());
        held.filter(|prefab| prefab.contains("glow_")).collect()
    };
    let mut events = Vec::new();
    for (ms, to) in [(0, 200), (200, 400), (400, 1_100)] {
        blow(&mut rig, ms, false);
        events.extend(rig.run(ms, to));
    }
    assert_eq!(glowing(&rig), [prefab_key(&glow(1))]);
    blow(&mut rig, 1_100, false);
    events.extend(rig.run(1_100, 1_500));
    assert_eq!(glowing(&rig), [prefab_key(&glow(2))]);
    // Each past the cooldown a fill before it would start: a hit the ward takes whole, a spike's,
    // a trap's.
    events.extend(rig.run(1_500, 2_200));
    rig.apply(alice, alice, WARD, Via::Applier, 2_200);
    blow(&mut rig, 2_250, false);
    events.extend(rig.run(2_250, 3_400));
    let now = rig.at(3_400);
    let spiked = rig.instance().sim.spiked(alice, 0.01, now);
    assert!(
        to(&spiked, 1)
            .iter()
            .any(|e| matches!(e, WorldEvent::PlayerHurt { .. }))
    );
    events.extend(rig.run(3_400, 4_600));
    blow(&mut rig, 4_600, true);
    events.extend(rig.run(4_600, 4_800));
    let pool = timed(&events, 1)
        .into_iter()
        .filter_map(|(_, event)| match event {
            WorldEvent::FuelChanged { kind, old, new, .. } if *kind == POOL => Some((*old, *new)),
            _ => None,
        });
    assert_eq!(
        pool.collect::<Vec<_>>(),
        [(0.0, 1.0), (1.0, 2.0), (2.0, 3.0)]
    );
}

/// The made-up triggers of faetrickster step FT1, and the marks they put on.
const FELL: &str = "abilities/test/fell";
const SECOND: &str = "abilities/test/second";
const FELL_MARK: &str = "abilities/test/fell_mark";
const SECOND_MARK: &str = "abilities/test/second_mark";

/// Faetrickster step FT1. Alice, at CooldownSpeed 100, wears a 0x12C of her health falling through
/// 20 % (f3, f7 0.2) with a 45 s cooldown, Bob one of every second hit taken (f0, f23 2), each
/// putting on a mark. Mob hits take Alice from 100 % to 65 % and 30 %, then to 15 %: the mark
/// comes at the tick after the crossing alone. From 50 %, a hit to 10 % 10 s on puts on none,
/// cooling, and the same at 50 s does. Bob's comes after his hits 2 and 4; his trigger taken off
/// after hit 5 and put on again counts from 0, so hit 6 brings none and hit 7 one. A mob wearing
/// Alice's trigger still hears its own fall.
#[test]
fn a_player_falling_through_a_share_fires_once_a_cooldown_and_f23_fires_every_second_hit() {
    let fell = trigger(FELL, FELL_MARK, |trigger| {
        trigger.on_fell = true;
        trigger.health_share = 0.2;
        trigger.cooldown = 45.0;
    });
    let second = trigger(SECOND, SECOND_MARK, |trigger| {
        trigger.on_taken = true;
        trigger.every = 2;
    });
    let marks =
        [FELL_MARK, SECOND_MARK].map(|path| prefab(path, 0x1D2, base(0.5), EffectDetail::Bare));
    let mut rig = Rig::new([fell, second].into_iter().chain(marks), Some(1));
    let speedy = |mut seed: PlayerSeed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    };
    let (alice, bob) = (rig.join_seeded(1, speedy), rig.join_seeded(2, speedy));
    let mob = rig.mob(1, PLAYER_HEALTH);
    for session in [1, 2] {
        let here = rig.view().player(SessionId(session)).unwrap().position;
        rig.place(session, here.x + 60.0, here.z);
    }
    rig.apply(alice, alice, FELL, Via::Applier, 0);
    let worn = rig.apply(bob, bob, SECOND, Via::Applier, 0);
    // A hit of `by` on `target` at `ms` of `share` of its most, no factor applied: the marks put
    // on in the ticks to 80 ms on, each with its tick and holder.
    let blow = |rig: &mut Rig, (by, target): (EntityId, EntityId), share: f32, ms: u64| {
        let now = rig.at(ms);
        let sim = &mut rig.instance().sim;
        let damage = DamageInfo {
            health_share: share,
            damage_type: -1,
            flags: crate::combat::NO_DAMAGE_FACTORS,
            ..DamageInfo::DEFAULT
        };
        let hit = Hit {
            dealer: sim.dealer_of(by, None, now).unwrap(),
            damage,
            form: HitForm::Direct,
            tags: &[],
            spike: false,
        };
        sim.land(target, &hit, now, Rolls::Never);
        let events = rig.run(ms, ms + 80);
        let marked = timed(&events, 1)
            .into_iter()
            .filter_map(|(ms, event)| match event {
                WorldEvent::EffectAdded { holder, prefab, .. } => {
                    Some((ms, *holder, prefab.clone()))
                }
                _ => None,
            });
        marked.collect::<Vec<_>>()
    };
    let at_half = |rig: &mut Rig| {
        let vitals = rig.instance().sim.ents.vitals.get_mut(&alice).unwrap();
        *vitals = crate::instance::Vitals::born(0.5 * vitals.max, vitals.max).unwrap();
    };
    let fell_mark = |ms: u64, holder: EntityId| vec![(ms, holder, prefab_key(FELL_MARK))];
    assert!(blow(&mut rig, (mob, alice), 0.35, 0).is_empty());
    assert!(blow(&mut rig, (mob, alice), 0.35, 1_000).is_empty());
    assert_eq!(
        blow(&mut rig, (mob, alice), 0.15, 2_000),
        fell_mark(2_040, alice)
    );
    at_half(&mut rig);
    assert!(blow(&mut rig, (mob, alice), 0.4, 12_000).is_empty());
    rig.run(12_080, 49_960);
    at_half(&mut rig);
    assert_eq!(
        blow(&mut rig, (mob, alice), 0.4, 50_000),
        fell_mark(50_040, alice)
    );
    // Bob's every second hit, his trigger's count starting again when it is put on anew.
    let mut seconds = Vec::new();
    for hit in 1..=7_u64 {
        let ms = 50_000 + 1_000 * hit;
        if hit == 6 {
            let ended = vec![added(worn.outcome())];
            rig.instance().sim.end_effects(ended, true);
            rig.apply(bob, bob, SECOND, Via::Applier, ms);
        }
        if !blow(&mut rig, (mob, bob), 0.01, ms).is_empty() {
            seconds.push(hit);
        }
    }
    assert_eq!(seconds, [2, 4, 7]);
    // A mob's own fall, as before.
    rig.apply(mob, mob, FELL, Via::Applier, 60_000);
    assert_eq!(
        blow(&mut rig, (alice, mob), 0.85, 60_000),
        fell_mark(60_040, mob)
    );
}

/// The Candy Barbarian's step CB2. Alice, at CooldownSpeed 100, wears a 0x12C of hits taken from
/// a brain (f8) with a 1 s cooldown and one of any hit taken (f0), each putting on a mark. The
/// mob's 5 at 0 s marks her by f8, its next at 0.5 s does not, cooling, its bullet's at 1.1 s does.
/// Bob's hit, no one's, and the mob's 0 put on no f8 mark; Bob's still puts on the f0 one.
#[test]
fn a_hit_taken_from_a_brain_fires_f8_but_a_players_no_ones_or_a_zero_one_does_not() {
    use crate::effects::NO_CASTER;
    use crate::instance::Dealer;
    let (brain, any) = ("abilities/test/brain", "abilities/test/any");
    let (brain_mark, any_mark) = ("abilities/test/brain_mark", "abilities/test/any_mark");
    let triggers = [
        trigger(brain, brain_mark, |trigger| {
            trigger.on_taken_by_brain = true;
            trigger.cooldown = 1.0;
        }),
        trigger(any, any_mark, |trigger| trigger.on_taken = true),
    ];
    let marks =
        [brain_mark, any_mark].map(|path| prefab(path, 0x1D2, base(0.05), EffectDetail::Bare));
    let mut rig = Rig::new(triggers.into_iter().chain(marks), Some(1));
    let speedy = |mut seed: PlayerSeed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    };
    let (alice, bob) = (rig.join_seeded(1, speedy), rig.join_seeded(2, speedy));
    let mob = rig.mob(1, 1e9);
    for session in [1, 2] {
        let here = rig.view().player(SessionId(session)).unwrap().position;
        rig.place(session, here.x + 60.0, here.z);
    }
    rig.apply(alice, alice, brain, Via::Applier, 0);
    rig.apply(alice, alice, any, Via::Applier, 0);
    // A hit of `amount` on Alice at `ms`, dealt as `dealt` makes `caster`'s (through its entity
    // `by`), the rig run up to it: the marks put on in the ticks to 80 ms on.
    type Blow = (EntityId, Option<EntityId>, fn(Dealer) -> Dealer);
    let mut clock = 0;
    let mut blow = |rig: &mut Rig, (caster, by, dealt): Blow, amount, ms| {
        rig.run(clock, ms);
        clock = ms + 80;
        let now = rig.at(ms);
        let sim = &mut rig.instance().sim;
        let hit = Hit {
            dealer: dealt(sim.dealer_of(caster, by, now).unwrap()),
            damage: flat(amount),
            form: HitForm::Direct,
            tags: &[],
            spike: false,
        };
        sim.land(alice, &hit, now, Rolls::Never);
        let events = rig.run(ms, ms + 80);
        let marked = timed(&events, 1)
            .into_iter()
            .filter_map(|(_, event)| match event {
                WorldEvent::EffectAdded { prefab, .. } => Some(prefab.clone()),
                _ => None,
            });
        marked.collect::<Vec<_>>()
    };
    let (both, any_mark) = (
        [brain_mark, any_mark].map(prefab_key),
        [prefab_key(any_mark)],
    );
    let own: fn(Dealer) -> Dealer = |dealer| dealer;
    assert_eq!(blow(&mut rig, (mob, None, own), 5, 0), both);
    assert_eq!(blow(&mut rig, (mob, None, own), 5, 500), any_mark);
    // A bullet's dealer names its mob (`Sim::dealer_of`).
    let bullet = Some(EntityId(u64::MAX));
    assert_eq!(blow(&mut rig, (mob, bullet, own), 5, 1_100), both);
    // Each past the cooldown: Bob's, no one's, the mob's 0.
    let nobody: fn(Dealer) -> Dealer = |dealer| Dealer {
        entity: NO_CASTER,
        ..dealer
    };
    assert_eq!(blow(&mut rig, (bob, None, own), 5, 2_200), any_mark);
    assert_eq!(blow(&mut rig, (mob, None, nobody), 5, 3_300), any_mark);
    assert!(blow(&mut rig, (mob, None, own), 0, 4_400).is_empty());
}

/// Knight step KN7. Bob holds Alice's damage share of a quarter and a ward of −0.25 (a shield that
/// clamps nothing); Alice, at CooldownSpeed 100, a ward of −0.5 and [`taken_fills`]. A mob's 800
/// on Bob takes 450 of him and gives Alice 75 naming the mob, told first, her pool 0 to 1. At
/// 1.3 s, in the window a spike opened at 1.2 s, she takes it again, her pool 1 to 2 with `glow_2`
/// on, and her window is not reopened: the mob's own hit at 1.52 s lands. Her share of Bob's hits
/// bounces nothing, and with her gone Bob takes all 600. A share of energy is not ready.
#[test]
fn a_damage_share_moves_a_quarter_of_a_friends_hit_to_its_caster_whatever_its_hit_window() {
    use trove_content::tables::{Readiness, Redirect};
    let (share, energy) = ("abilities/test/share", "abilities/test/share_energy");
    let redirect = |path, energy| {
        let detail = EffectDetail::Redirect(Redirect {
            health: 0.25,
            energy,
        });
        prefab(path, 0x32C, base(12.0), detail)
    };
    let never = shield(-1, -1.0, false);
    let friend = vec![modifier(11, op::ADD, -0.25, "testfriend")];
    let wards = [
        ward(WARD, 12.0, halving(), never.clone()),
        ward("abilities/test/friend_ward", 12.0, friend, never),
    ];
    let shares = [redirect(share, 0.0), redirect(energy, 0.5)];
    let prefabs = taken_fills().into_iter().chain(wards).chain(shares);
    let mut rig = Rig::new(prefabs, Some(1));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    let bob = rig.join(2);
    let mob = rig.mob(2, 1e9);
    let here = rig.view().player(SessionId(2)).unwrap().position;
    rig.place(1, here.x + 60.0, here.z);
    rig.place(2, here.x + 60.0, here.z + 2.0);
    for (holder, caster, path) in [
        (alice, alice, PROC),
        (alice, alice, GLOWS),
        (alice, alice, WARD),
        (bob, bob, "abilities/test/friend_ward"),
        (bob, alice, share),
    ] {
        rig.apply(holder, caster, path, Via::Applier, 0);
    }
    // The mob's flat 800 on `target` at `ms`: each player's hurt Bob is told, with who dealt it.
    let blow = |rig: &mut Rig, target, ms| {
        let now = rig.at(ms);
        let sim = &mut rig.instance().sim;
        let dealer = sim.dealer_of(mob, None, now).unwrap();
        let (form, tags) = (HitForm::Direct, &[][..]);
        let hit = Hit {
            dealer,
            damage: flat(800),
            form,
            tags,
            spike: false,
        };
        let landing = sim.land(target, &hit, now, Rolls::Never).unwrap();
        (to(&landing.events, 2).into_iter())
            .filter_map(|event| match event {
                WorldEvent::PlayerHurt {
                    victim,
                    attacker,
                    amount,
                    ..
                } => Some((*victim, *attacker, *amount)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let shared = [(alice, mob, 75.0), (bob, mob, 450.0)];
    assert_eq!(blow(&mut rig, bob, 0), shared);
    let mut events = rig.run(0, 1_200);
    let now = rig.at(1_200);
    let spiked = rig.instance().sim.spiked(alice, 0.01, now);
    let hurt = |event: &&WorldEvent| matches!(event, WorldEvent::PlayerHurt { .. });
    assert!(to(&spiked, 1).iter().any(hurt));
    assert_eq!(blow(&mut rig, bob, 1_300), shared);
    events.extend(rig.run(1_200, 1_520));
    assert_eq!(blow(&mut rig, alice, 1_520), [(alice, mob, 400.0)]);
    let pool = timed(&events, 1)
        .into_iter()
        .filter_map(|(_, event)| match event {
            WorldEvent::FuelChanged { kind, old, new, .. } if *kind == POOL => Some((*old, *new)),
            _ => None,
        });
    assert_eq!(pool.collect::<Vec<_>>(), [(0.0, 1.0), (1.0, 2.0)]);
    let held = rig.effects().on(alice).map(|effect| effect.prefab.clone());
    assert!(held.collect::<Vec<_>>().contains(&prefab_key(&glow(2))));
    // Alice holding Bob's share bounces nothing back to him.
    rig.apply(alice, bob, share, Via::Applier, 2_000);
    assert_eq!(blow(&mut rig, bob, 2_000), shared);
    rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    assert_eq!(blow(&mut rig, bob, 3_000), [(bob, mob, 600.0)]);
    let prefabs = &rig.view().content().prefabs;
    assert!(Readiness::of_chain(share, prefabs).chain_ready());
    assert!(!Readiness::of_chain(energy, prefabs).chain_ready());
}

// ----- the shield -----

#[test]
fn a_mobs_swing_and_bullet_on_a_shielded_player_take_nothing_and_tell_nobody_until_its_end() {
    let mut rig = Rig::new(
        [ward(WARD, 6.0, halving(), shield(-1, 0.0, false))],
        Some(1),
    );
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    let fly = rig.fly(1);
    rig.apply(alice, alice, WARD, Via::Applier, 0);
    let warded = rig.run(0, 6_000);
    assert!(swings(&warded, mob) > 0 && shots(&warded, fly) > 0);
    assert!(hurts(&warded, mob).is_empty() && hurts(&warded, fly).is_empty());
    assert!(nothing(&warded, 1).is_empty());
    // The ward ends at the first tick past 6 s: the swings and bullets land again, whole.
    let after = rig.run(6_000, 12_000);
    let landed = |attacker| -> Vec<f64> {
        hurts(&after, attacker)
            .into_iter()
            .map(|(victim, amount, form)| {
                assert_eq!((victim, form), (alice, HitForm::Direct));
                amount
            })
            .collect()
    };
    assert!(!landed(mob).is_empty());
    assert!(!landed(fly).is_empty());
    assert!(
        landed(mob)
            .iter()
            .all(|amount| (*amount - PLAYER_HEALTH * 0.03).abs() < 1e-9)
    );
}

#[test]
fn a_players_hit_on_a_shielded_player_tells_its_attacker_alone_that_it_took_nothing() {
    let mut rig = Rig::new(
        [ward(WARD, 6.0, halving(), shield(-1, 0.0, false))],
        Some(1),
    );
    let alice = rig.join(1);
    let bob = rig.join(2);
    rig.pvp();
    rig.apply(alice, alice, WARD, Via::Applier, 0);
    let struck = rig.strike(2, Strike::Ability, flat(1_000), 100);
    assert_eq!(
        to(&struck, 2),
        [&WorldEvent::NothingDealt {
            attacker: bob,
            target: alice
        }]
    );
    assert!(to(&struck, 1).is_empty());
}

#[test]
fn a_hit_with_f24_passes_the_shield_halved_and_one_with_flag_bit_2_passes_whole() {
    let mut rig = Rig::new(
        [ward(WARD, 6.0, halving(), shield(-1, 0.0, false))],
        Some(1),
    );
    let alice = rig.join(1);
    let bob = rig.join(2);
    rig.pvp();
    rig.apply(alice, alice, WARD, Via::Applier, 0);
    let taken = |rig: &mut Rig, damage: DamageInfo, ms: u64| -> Vec<f64> {
        hurts(&now(rig.strike(2, Strike::Ability, damage, ms), ms), bob)
            .into_iter()
            .map(|(victim, amount, _)| {
                assert_eq!(victim, alice);
                amount
            })
            .collect()
    };
    let passing = DamageInfo {
        passes_shields: true,
        ..flat(1_000)
    };
    assert_eq!(taken(&mut rig, passing, 100), [500.0]);
    let unfactored = DamageInfo {
        flags: crate::combat::NO_DAMAGE_FACTORS,
        ..flat(1_000)
    };
    // Past the first's hit window.
    assert_eq!(taken(&mut rig, unfactored, 400), [1_000.0]);
    // After the ward's end, a plain hit lands whole.
    rig.run(400, 6_040);
    assert_eq!(taken(&mut rig, flat(1_000), 6_100), [1_000.0]);
}

#[test]
fn a_shield_stops_after_its_uses_and_goes_after_them_when_f8_is_set() {
    for consumed in [true, false] {
        let mut rig = Rig::new(
            [ward(WARD, 60.0, Vec::new(), shield(2, 0.0, consumed))],
            Some(1),
        );
        let alice = rig.join(1);
        let bob = rig.join(2);
        rig.pvp();
        let id = added(rig.apply(alice, alice, WARD, Via::Applier, 0).outcome());
        let first = rig.strike(2, Strike::Ability, flat(1_000), 100);
        assert_eq!(nothing(&now(first, 100), 2), [(100, bob, alice)]);
        let second = rig.strike(2, Strike::Ability, flat(1_000), 200);
        assert_eq!(nothing(&now(second.clone(), 200), 2), [(200, bob, alice)]);
        let removed = to(&second, 1).iter().any(
            |event| matches!(event, WorldEvent::EffectRemoved { effect, .. } if *effect == id),
        );
        assert_eq!(removed, consumed);
        assert_eq!(rig.effects().get(id).is_some(), !consumed);
        // The third hit lands, the shield spent or gone.
        let third = now(rig.strike(2, Strike::Ability, flat(1_000), 300), 300);
        assert_eq!(hurts(&third, bob), [(alice, 1_000.0, HitForm::Direct)]);
    }
}

#[test]
fn a_shields_distance_gate_and_least_share_choose_the_hits_it_clamps() {
    let gated = Shield {
        min_distance: 2,
        max_distance: 6,
        ..shield(-1, 0.0, false)
    };
    let mut rig = Rig::new([ward(WARD, 60.0, Vec::new(), gated)], Some(1));
    let alice = rig.join(1);
    let bob = rig.join(2);
    rig.pvp();
    rig.apply(alice, alice, WARD, Via::Applier, 0);
    // Bob shoots from 1, 4 and 8 blocks along +x, each past the last one's hit window: only the
    // hit from 4 is clamped.
    let mut away = 0.0;
    for (distance, lands, ms) in [(1.0, true, 100), (4.0, false, 400), (8.0, true, 700)] {
        rig.step(2, distance - away, 0.0);
        away = distance;
        let from = rig.view().player(SessionId(2)).unwrap().position;
        let shot = Strike::Shot {
            origin: [from.x, from.y + 1.0, from.z],
            direction: [-1.0, 0.0, 0.0],
        };
        let struck = now(rig.strike(2, shot, flat(1_000), ms), ms);
        assert_eq!(!hurts(&struck, bob).is_empty(), lands, "{distance}");
        assert_eq!(nothing(&struck, 2).is_empty(), lands, "{distance}");
    }
    // A least share of 0.5 of her 10,000: 4,000 lands, 6,000 is clamped.
    let mut rig = Rig::new(
        [ward(WARD, 60.0, Vec::new(), shield(-1, 0.5, false))],
        Some(1),
    );
    let alice = rig.join(1);
    let bob = rig.join(2);
    rig.pvp();
    rig.apply(alice, alice, WARD, Via::Applier, 0);
    let small = now(rig.strike(2, Strike::Ability, flat(4_000), 100), 100);
    assert_eq!(hurts(&small, bob), [(alice, 4_000.0, HitForm::Direct)]);
    let large = now(rig.strike(2, Strike::Ability, flat(6_000), 400), 400);
    assert_eq!(nothing(&large, 2), [(400, bob, alice)]);
}

// ----- the periodic spawner (the chloromancer's step C3) -----

#[test]
fn a_periodic_spawner_hits_what_its_finder_finds_at_each_fire_on_its_own_period_however_refreshed()
{
    const AURA: &str = "abilities/test/aura";
    let pulse = Pulse {
        applies: Applies {
            effect: prefab_key(DOT),
            by_holder: true,
            ..Applies::default()
        },
        period: 0.8,
        at_holder: false,
        keeps_holder: false,
        shape: None,
        bone: String::new(),
        offset: [0.0; 3],
        delay: 0.0,
    };
    let mut aura = Prefab {
        finder: Some(Finder {
            count: 16,
            source: "Chunk".into(),
            shape: Some(MeleeShape::Sphere { radius: 5.0 }),
            bone: None,
            offset: [0.0; 3],
            types: vec![0, 44],
            everywhere: false,
            filter: Filter::class("Hostile"),
            sort: "None".into(),
            sort_types: Vec::new(),
        }),
        ..prefab(AURA, 0x108, base(10.0), EffectDetail::Pulse(pulse))
    };
    // Refreshable (f6), as a refresh needs since gaps step G4.
    aura.refreshes.refreshable = true;
    let nothing = || hit(0, 4, 0.0, "");
    let burn = dot(DOT, 0.1, 1.0, hit(10, 1, 1.0, ""), nothing(), nothing());
    let mut rig = Rig::new([aura, burn], Some(1));
    let alice = rig.join(1);
    let first = rig.mob(1, 1e9);
    // Its first fire comes with its add; Alice puts it on again every 0.32 s, and a second mob
    // comes at 1 s.
    let mut events = now(rig.apply(alice, alice, AURA, Via::Applier, 0).events, 0);
    let mut second = None;
    for ms in (40..=2_520).step_by(40) {
        events.extend(rig.run(ms - 40, ms));
        if ms == 1_000 {
            second = Some(rig.mob(1, 1e9));
        }
        if ms % 320 == 0 {
            let refreshed = rig.apply(alice, alice, AURA, Via::Applier, ms);
            assert!(matches!(refreshed.outcome(), Some(Outcome::Refreshed(_))));
            events.extend(now(refreshed.events, ms));
        }
    }
    // Every 0.8 s from its add, each fire's 10 + 1.0 x spell damage on what it finds then.
    let times = |mob| -> Vec<u64> {
        mob_hits(&events, 1, mob)
            .into_iter()
            .map(|(ms, amount, ..)| {
                assert_eq!(amount, 210.0);
                ms
            })
            .collect()
    };
    assert_eq!(times(first), [0, 800, 1_600, 2_400]);
    assert_eq!(times(second.unwrap()), [1_600, 2_400]);
}
