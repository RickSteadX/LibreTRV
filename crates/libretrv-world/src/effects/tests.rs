//! The effect store's rules on made-up prefabs built through libretrv-content's structs (module
//! docs), in a hub of the registry with made-up players and mobs. The chain test mirrors the ice
//! mage's iceshards chain (the note's sections 2.1 and 4.1) under made-up paths and numbers.

use crate::data::Data;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    ApplyEffects, AtSpawn, Condition, Drain, Effect as Component, EffectDetail, FuelDef, FuelDefs,
    FuelMode, HealingParameters, Intercept, InterceptEntry, OwnerCheck, Periodic, Prefab, Prefabs,
    Remove, Requirements, Shield, StatEffect, Stun, prefab_key,
};
use libretrv_store::{Store, WorldId, WorldKind};

use super::*;
use crate::ability_entities::EntitySpawn;
use crate::entities::Birth;
use crate::mobs::sheet::{FIRST_EFFECT_KEY, WALK_SLOW_KEY};
use crate::mobs::{MobAttack, MobSeed, firefly_attack};
use crate::registry::Registry;
use crate::stats::op;
use crate::test_rig::*;
use crate::{
    BlockCatalog, ClassCatalog, ColumnSet, ColumnTerrain, PlayerSeed, Position, Rotation,
    SessionId, ShellTemplate, Strike, WorldContent, WorldFactory, WorldSpec, WorldTarget,
};

/// The made-up pool the conditions read, of at most 6 (the Tomb Raiser's souls).
const SOULS: u32 = 1;

// made-up prefabs

/// A duration that never ends: the base's default, −FLT_MAX.
const NEVER: f32 = f32::MIN;

fn tagged(mut prefab: Prefab, tags: &[&str]) -> Prefab {
    prefab.tags = tags.iter().map(|tag| (*tag).to_owned()).collect();
    prefab
}

fn unique(mut prefab: Prefab) -> Prefab {
    if let Some(effect) = &mut prefab.effect {
        effect.base.unique = true;
    }
    prefab
}

/// `prefab` refreshable (f6), with `own_caster` by its own caster alone (f18): its re-apply
/// refreshes a held copy rather than adding one.
fn refreshable(mut prefab: Prefab, own_caster: bool) -> Prefab {
    prefab.refreshes.refreshable = true;
    prefab.refreshes.own_caster = own_caster;
    prefab
}

fn immune(mut prefab: Prefab, tags: &[&str]) -> Prefab {
    if let Some(effect) = &mut prefab.effect {
        effect.base.immunity = tags.iter().map(|tag| (*tag).to_owned()).collect();
    }
    prefab
}

/// A snare: MovementSpeed × `factor` for `duration`, the holder its mods' source.
fn snare(path: &str, duration: f32, factor: f32) -> Prefab {
    stats(
        path,
        duration,
        vec![modifier(8, op::MULTIPLY, factor, "testsnare")],
        true,
    )
}

/// A 0x5C applying `list`.
fn applier(path: &str, list: &[&str]) -> Prefab {
    prefab(
        path,
        0x5C,
        base(NEVER),
        EffectDetail::Apply(ApplyEffects {
            effects: list.iter().map(|path| prefab_key(path)).collect(),
            ..ApplyEffects::default()
        }),
    )
}

/// An intercept (0x1B4) of `mode`, each entry (what it applies, what it catches), with its
/// same-caster flag (f6) and its removal after a fire (f3).
fn intercept(
    path: &str,
    duration: f32,
    mode: i64,
    same_caster: bool,
    removes: bool,
    entries: &[(&str, &str)],
) -> Prefab {
    prefab(
        path,
        0x1B4,
        base(duration),
        EffectDetail::Intercept(Intercept {
            mode,
            removes,
            own_caster: same_caster,
            entries: entries
                .iter()
                .map(|(into, catches)| InterceptEntry {
                    into: if into.is_empty() {
                        String::new()
                    } else {
                        prefab_key(into)
                    },
                    intercepts: vec![prefab_key(catches)],
                })
                .collect(),
            cast: true,
            sourced: false,
        }),
    )
}

/// A spawn-prefabs effect (0x11A) spawning a made-up explosion at its holder.
fn spawner(path: &str) -> Prefab {
    crate::test_rig::spawner(path, "abilities/test/blast", &[])
}

// the rig

/// A hub with the effects `prefabs`, its players and mobs made up.
struct Rig {
    store: Store,
    registry: Registry,
    world: WorldId,
    t0: Instant,
}

impl Rig {
    fn new(prefabs: impl IntoIterator<Item = Prefab>) -> Self {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let souls = FuelDef {
            max: 6.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        let classes = ClassCatalog::from_classes(&[class("knight"), class("solarion")]).unwrap();
        let content = Arc::new(
            WorldContent::new(blocks, classes)
                .with_prefabs(Prefabs::from_prefabs(prefabs))
                .with_fuels(FuelDefs::from_defs([(SOULS, souls)])),
        );
        // The hub's flat ground about the origin; a tier's world on its generated ground.
        let flat = flat_hub(&content.blocks);
        let blocks = content.blocks.clone();
        let factory = move |spec: &WorldSpec<'_>| {
            let mut setup = flat.setup(spec)?;
            if let Some(world) = spec.tier {
                let column = crate::worldgen::tests::captured(
                    [0, 0],
                    None,
                    false,
                    crate::worldgen::tests::layered(40),
                );
                let template = ShellTemplate::from_shells(&[column.shell()]);
                let ground = crate::AdventureGround::new(world, template)?;
                let spawn = ground.spawn_column();
                let set = ColumnSet::adventure(ground, [crate::column_origin(spawn[0], spawn[1])])?;
                setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
            }
            Ok(setup)
        };
        let mut registry = registry(content, factory);
        let world = registry.ensure_hub(&mut store).unwrap();
        Self {
            store,
            registry,
            world,
            t0: Instant::now(),
        }
    }

    /// The player of `session`, a made-up account, in the rig's world: its entity.
    fn join(&mut self, session: u64) -> EntityId {
        self.join_told(session);
        self.registry.player(SessionId(session)).unwrap().entity
    }

    /// The player of `session`, a made-up account, in the rig's world: what it is told.
    fn join_told(&mut self, session: u64) -> Vec<Outgoing> {
        let account = account(&mut self.store, session);
        let world = self.world;
        self.registry
            .join(
                &mut self.store,
                world,
                SessionId(session),
                PlayerSeed::new(account),
            )
            .unwrap()
    }

    /// Makes the rig's world, which later players join, a novice adventure world on its ground.
    fn adventure(&mut self) {
        self.adventure_at(crate::worlds::ZoneLevel::NOVICE);
    }

    /// [`Rig::adventure`] of the zone level `level`.
    fn adventure_at(&mut self, level: crate::worlds::ZoneLevel) {
        let seed = crate::worlds::TierWorld::seed_for(0, level);
        let made = self.registry.tier_world(&mut self.store, level, 0, seed);
        self.world = made.unwrap();
    }

    /// `count` mobs of `seed` beside `session`'s player, born at the rig's start.
    fn mobs(&mut self, session: u64, seed: MobSeed, count: usize) -> Vec<EntityId> {
        spawn(&mut self.registry, session, seed, count, self.t0)
    }

    fn mob(&mut self, session: u64) -> EntityId {
        self.mobs(session, MobSeed::new("testmob", Data::builtin(), 1000.0), 1)[0]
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
        source: Option<i64>,
        prefab: &str,
        via: Via,
        ms: u64,
    ) -> Application {
        let now = self.at(ms);
        self.instance()
            .sim
            .apply((holder, caster, source), prefab, via, now)
    }

    fn tick_effects(&mut self, ms: u64) -> Vec<Outgoing> {
        let now = self.at(ms);
        self.instance().sim.tick_effects(now)
    }

    /// Bob's (session 2's) strike for 300 at `ms` in the hub made PvP, which hurts Alice.
    fn hurt_by_bob(&mut self, ms: u64) {
        pvp(&mut self.registry, &mut self.store, self.world);
        let now = self.at(ms);
        self.registry
            .strike(
                SessionId(2),
                Strike::Ability,
                Some(&flat_hit(300)),
                now,
                &|_| true,
            )
            .unwrap();
    }

    /// The effects' part of the instance's tick at `ms`: the ends, then the periodic self-applies.
    fn tick_timers(&mut self, ms: u64) -> Vec<Outgoing> {
        let now = self.at(ms);
        let sim = &mut self.instance().sim;
        let mut events = sim.tick_effects(now);
        events.extend(sim.tick_periodic(now).events);
        events
    }

    /// Makes `entity`, whose id the test drew, an ability entity that holds effects, as the birth
    /// of a 0x140 prefab does: no id drawn and no one told (rule 3 of `entities.rs`).
    fn hold(&mut self, entity: EntityId) {
        self.hold_told(entity, entity, None, Vec::new());
    }

    /// [`Rig::hold`] cast by `caster`, gone after `lifetime` seconds (0x142), told to `told`.
    fn hold_told(
        &mut self,
        entity: EntityId,
        caster: EntityId,
        lifetime: Option<f64>,
        told: Vec<SessionId>,
    ) {
        let prefab = Prefab {
            path: prefab_key("abilities/test/holder"),
            components: vec![0x140],
            at_spawn: Some(AtSpawn::default()),
            lifetime,
            ..Prefab::default()
        };
        let spawn = EntitySpawn::new(&prefab.path, [0.0; 3], caster);
        let birth = Birth::Ability {
            prefab: &prefab,
            spawn: &spawn,
            stats: None,
            sheet: None,
            told,
            born: self.at(0),
            held: None,
        };
        self.instance().sim.ents.spawn(entity, birth);
    }

    /// Takes the entity `entity` away, as its removal does, telling no one: no one was told of it.
    fn despawn(&mut self, entity: EntityId) {
        assert!(self.instance().sim.despawn(entity).is_empty());
    }

    /// The prefabs `holder` holds, in id order.
    fn held(&self, holder: EntityId) -> Vec<String> {
        self.effects()
            .on(holder)
            .map(|effect| effect.prefab.clone())
            .collect()
    }
}

// CanApply

const MARK: &str = "abilities/test/mark";

#[test]
fn a_unique_effect_is_refused_while_its_holder_holds_it_from_any_caster() {
    let mut rig = Rig::new([unique(bare(MARK, 1.0))]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mob = rig.mob(1);
    added(rig.apply(mob, alice, None, MARK, Via::Hit, 0).outcome());
    for caster in [bob, alice] {
        let again = rig.apply(mob, caster, None, MARK, Via::Hit, 100);
        assert_eq!(again.outcome(), Some(&Outcome::Refused(Refusal::Unique)));
        assert!(again.events.is_empty());
    }
    // Once it ended, it lands again.
    rig.tick_effects(1_040);
    added(rig.apply(mob, bob, None, MARK, Via::Hit, 1_100).outcome());
    assert_eq!(rig.held(mob), [prefab_key(MARK)]);
}

#[test]
fn an_immunity_tag_among_the_holders_effects_refuses_an_effect() {
    let ward = tagged(bare("abilities/test/ward", 5.0), &["TestWard"]);
    let warded = immune(bare("abilities/test/warded", 5.0), &["testward"]);
    let calm = immune(bare("abilities/test/calm", 5.0), &["transient"]);
    let mut rig = Rig::new([ward, warded, calm]);
    let alice = rig.join(1);
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 2);
    rig.apply(mobs[0], alice, None, "abilities/test/ward", Via::Hit, 0);
    let refused = rig.apply(mobs[0], alice, None, "abilities/test/warded", Via::Hit, 10);
    assert_eq!(
        refused.outcome(),
        Some(&Outcome::Refused(Refusal::Immune("testward".into())))
    );
    added(
        rig.apply(mobs[1], alice, None, "abilities/test/warded", Via::Hit, 10)
            .outcome(),
    );
    // The tag an applier adds counts as the holder's: mob 0 holds `ward` from a hit and takes
    // `calm`; mob 1 then gets `ward` from an applier, which makes it carry `transient`.
    added(
        rig.apply(mobs[0], alice, None, "abilities/test/calm", Via::Hit, 20)
            .outcome(),
    );
    rig.apply(
        mobs[1],
        alice,
        None,
        "abilities/test/ward",
        Via::Applier,
        20,
    );
    assert_eq!(
        rig.apply(mobs[1], alice, None, "abilities/test/calm", Via::Hit, 30)
            .outcome(),
        Some(&Outcome::Refused(Refusal::Immune("transient".into())))
    );
}

/// A mob of a kind whose prefab carries a tag refuses an effect immune to it, through its kind
/// ([`crate::mobs::MobKind::of`]); a mob of no prefab takes it.
#[test]
fn a_mob_whose_prefab_tag_makes_it_immune_refuses_that_effect() {
    use libretrv_content::tables::BlockAttacks;
    let mut rig = Rig::new([immune(bare("abilities/test/warded", 5.0), &["testward"])]);
    let alice = rig.join(1);
    let data = Data::builtin();
    let (_, entry) = data.roster().next().unwrap();
    let prefab = tagged(Prefab::default(), &["TestWard"]);
    let kind = crate::MobKind::of(
        entry,
        &prefab,
        &Prefabs::default(),
        (
            &BlockAttacks::default(),
            &libretrv_content::tables::CreatureSwings::default(),
            &libretrv_content::tables::CreatureKeys::default(),
            &libretrv_content::tables::CreatureShots::default(),
        ),
        data,
    );
    let seed = || MobSeed::new("testmob", data, 1000.0);
    let warded = rig.mobs(1, seed().with_kind(&kind), 1)[0];
    let plain = rig.mobs(1, seed(), 1)[0];
    assert_eq!(
        rig.apply(warded, alice, None, "abilities/test/warded", Via::Hit, 0)
            .outcome(),
        Some(&Outcome::Refused(Refusal::Immune("testward".into())))
    );
    added(
        rig.apply(plain, alice, None, "abilities/test/warded", Via::Hit, 0)
            .outcome(),
    );
}

#[test]
fn a_running_cooldown_for_its_path_refuses_an_effect_on_a_player() {
    let mut rig = Rig::new([bare(MARK, 1.0)]);
    let alice = rig.join(1);
    rig.registry
        .player_mut(SessionId(1))
        .unwrap()
        .cooldowns_mut()
        .start(&prefab_key(MARK), 2.0, "", "", 1, false);
    assert!(!can_apply(rig.view(), alice, alice, MARK, rig.at(0)));
    assert_eq!(
        rig.apply(alice, alice, None, MARK, Via::Applier, 0)
            .outcome(),
        Some(&Outcome::Refused(Refusal::Cooldown))
    );
}

/// A slot swap of base f6 false is refused while its holder holds any slot swap.
#[test]
fn a_slot_swap_of_base_f6_false_is_refused_while_its_holder_holds_any_slot_swap() {
    use libretrv_content::tables::{SLOT_SWAP_COMPONENT, SlotSwap};
    const STEALTH: &str = "abilities/test/stealth_swap";
    const FINAL: &str = "abilities/test/final_swap";
    const FLIP: &str = "abilities/test/flip_swap";
    let swap = |path: &str, plays, duration| {
        let detail = EffectDetail::SlotSwap(SlotSwap {
            plays,
            picker: 17,
            ends_at_begin: false,
            ends_mid_use: true,
        });
        prefab(path, SLOT_SWAP_COMPONENT, base(duration), detail)
    };
    let mut rig = Rig::new([
        refreshable(swap(STEALTH, 19, 2.0), false),
        swap(FINAL, 23, 8.0),
        refreshable(swap(FLIP, 19, 2.0), false),
    ]);
    let alice = rig.join(1);
    added(
        rig.apply(alice, alice, None, STEALTH, Via::Applier, 0)
            .outcome(),
    );
    assert!(!can_apply(rig.view(), alice, alice, FINAL, rig.at(100)));
    assert_eq!(
        rig.apply(alice, alice, None, FINAL, Via::Applier, 100)
            .outcome(),
        Some(&Outcome::Refused(Refusal::SwapHeld))
    );
    rig.tick_effects(2_040);
    assert!(rig.held(alice).is_empty());
    assert!(can_apply(rig.view(), alice, alice, FINAL, rig.at(2_100)));
    added(
        rig.apply(alice, alice, None, FINAL, Via::Applier, 2_100)
            .outcome(),
    );
    added(
        rig.apply(alice, alice, None, FLIP, Via::Applier, 2_200)
            .outcome(),
    );
    assert_eq!(rig.held(alice), [prefab_key(FLIP)]);
}

#[test]
fn can_apply_asks_canapply_alone_and_refuses_a_missing_holder_or_prefab() {
    let guard = intercept(
        "abilities/test/guard",
        NEVER,
        1,
        false,
        false,
        &[("", MARK)],
    );
    let mut rig = Rig::new([unique(bare(MARK, 1.0)), guard]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    assert!(can_apply(rig.view(), mob, alice, MARK, rig.at(0)));
    assert!(!can_apply(
        rig.view(),
        mob,
        alice,
        "abilities/test/none",
        rig.at(0)
    ));
    assert!(!can_apply(
        rig.view(),
        EntityId(999_999),
        alice,
        MARK,
        rig.at(0)
    ));
    // An intercept that would block it is not asked.
    rig.apply(mob, alice, None, "abilities/test/guard", Via::Hit, 0);
    assert!(can_apply(rig.view(), mob, alice, MARK, rig.at(0)));
    assert!(matches!(
        rig.apply(mob, alice, None, MARK, Via::Hit, 10).outcome(),
        Some(Outcome::Intercepted { blocked: true, .. })
    ));
    // Missing prefabs and holders are refused by an apply too.
    assert_eq!(
        rig.apply(mob, alice, None, "abilities/test/none", Via::Hit, 20)
            .outcome(),
        Some(&Outcome::Refused(Refusal::Unknown))
    );
    assert_eq!(
        rig.apply(EntityId(999_999), alice, None, MARK, Via::Hit, 20)
            .outcome(),
        Some(&Outcome::Refused(Refusal::NoHolder))
    );
}

// refresh, duration, expiry

const SNARE: &str = "abilities/test/snare";

#[test]
fn a_copy_from_the_same_caster_refreshes_and_one_from_another_caster_is_added() {
    let mut rig = Rig::new([refreshable(snare(SNARE, 2.0, 0.5), true)]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mob = rig.mob(1);
    let first = rig.apply(mob, alice, Some(101), SNARE, Via::Applier, 0);
    let id = added(first.outcome());
    assert!(matches!(
        to(&first.events, 2)[0],
        WorldEvent::EffectAdded { effect, map: EffectMap::F1, source: Some(101), transient: true, caster, team: PLAYER_TEAM, component: 0x110, start, .. }
            if *effect == id && *caster == alice && *start == rig.at(0)
    ));
    // Alice again: the same copy, its start set again and its source patched.
    let again = rig.apply(mob, alice, Some(202), SNARE, Via::Applier, 500);
    assert_eq!(again.outcome(), Some(&Outcome::Refreshed(id)));
    let held = rig.effects().get(id).unwrap();
    assert_eq!(
        (held.start, held.end, held.source),
        (rig.at(500), Some(rig.at(2_500)), Some(202))
    );
    let refreshed = to(&again.events, 1);
    assert_eq!(refreshed.len(), 1, "a refresh changes no mod");
    let WorldEvent::EffectRefreshed {
        effect,
        map,
        component,
        index,
        source,
        start: then,
        ..
    } = refreshed[0]
    else {
        panic!("{refreshed:?}");
    };
    assert_eq!(
        (*effect, *map, *component, *index, *source, *then),
        (id, EffectMap::F1, 0x110, 136, Some(202), rig.at(500))
    );
    // A hit's copy carries no source: nothing to patch.
    let hit = rig.apply(mob, alice, None, SNARE, Via::Hit, 600);
    assert_eq!(hit.outcome(), Some(&Outcome::Refreshed(id)));
    assert!(matches!(
        to(&hit.events, 1)[0],
        WorldEvent::EffectRefreshed { source: None, .. }
    ));
    assert_eq!(rig.effects().get(id).unwrap().source, Some(202));
    // Bob's is a copy of its own.
    let other = added(rig.apply(mob, bob, None, SNARE, Via::Hit, 700).outcome());
    assert_ne!(other, id);
    assert_eq!(rig.effects().on(mob).count(), 2);
    // Each ends on its own: Alice's at 2.6 s, Bob's at 2.7 s.
    rig.tick_effects(2_640);
    assert_eq!(
        rig.effects().on(mob).map(|e| e.id).collect::<Vec<_>>(),
        [other]
    );
    // An add without a source keeps none: a refresh that carries one patches nothing (the
    // goldens' `icicledrop_effect_snare` refreshes, f5 alone).
    let bare_mob = rig.mob(1);
    let unsourced = added(
        rig.apply(bare_mob, alice, None, SNARE, Via::Hit, 2_700)
            .outcome(),
    );
    let sourced = rig.apply(bare_mob, alice, Some(303), SNARE, Via::Hit, 2_800);
    assert_eq!(sourced.outcome(), Some(&Outcome::Refreshed(unsourced)));
    assert!(matches!(
        to(&sourced.events, 1)[0],
        WorldEvent::EffectRefreshed { source: None, start, .. } if *start == rig.at(2_800)
    ));
    assert_eq!(rig.effects().get(unsourced).unwrap().source, None);
}

#[test]
fn an_effect_ends_at_the_first_tick_past_its_duration() {
    let mut rig = Rig::new([bare(MARK, 1.0), bare("abilities/test/lasting", NEVER)]);
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1);
    let id = added(rig.apply(mob, alice, None, MARK, Via::Hit, 0).outcome());
    added(
        rig.apply(mob, alice, None, "abilities/test/lasting", Via::Hit, 0)
            .outcome(),
    );
    assert!(rig.tick_effects(960).is_empty());
    // At its end, not past it: still held.
    assert!(rig.tick_effects(1_000).is_empty());
    let ended = rig.tick_effects(1_040);
    for session in [1, 2] {
        assert_eq!(
            to(&ended, session),
            [&WorldEvent::EffectRemoved {
                holder: mob,
                effect: id,
                map: EffectMap::F0,
            }]
        );
    }
    // A negative duration never ends.
    assert!(rig.tick_effects(3_600_000).is_empty());
    assert_eq!(rig.held(mob), [prefab_key("abilities/test/lasting")]);
}

#[test]
fn a_players_effect_lasts_its_duration_times_f7_and_a_mobs_its_duration() {
    let mut long = bare(MARK, 2.0);
    if let Some(effect) = &mut long.effect {
        effect.base.factor = 1.5;
        effect.base.player_factor = 0.5;
    }
    let mut rig = Rig::new([long]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let on_player = added(
        rig.apply(alice, alice, None, MARK, Via::Applier, 0)
            .outcome(),
    );
    let on_mob = added(rig.apply(mob, alice, None, MARK, Via::Hit, 0).outcome());
    // 2 × 1.5 = 3 s on the mob, × 0.5 = 1.5 s on the player.
    assert_eq!(
        rig.effects().get(on_player).unwrap().end,
        Some(rig.at(1_500))
    );
    assert_eq!(rig.effects().get(on_mob).unwrap().end, Some(rig.at(3_000)));
    rig.tick_effects(1_520);
    assert!(rig.effects().get(on_player).is_none());
    assert!(rig.effects().get(on_mob).is_some());
    rig.tick_effects(3_040);
    assert!(rig.effects().is_empty());
}

// the kinds

#[test]
fn a_0x5c_applies_its_list_to_the_same_holder_and_caster_as_an_applier_in_map_f1() {
    let list = applier("abilities/test/list", &[MARK, "abilities/test/marked"]);
    let marked = tagged(bare("abilities/test/marked", 1.0), &["transient"]);
    let mut rig = Rig::new([list, bare(MARK, 1.0), marked]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let ran = rig.apply(mob, alice, Some(77), "abilities/test/list", Via::Hit, 0);
    let steps: Vec<(&str, u8)> = ran
        .steps
        .iter()
        .map(|step| (step.prefab.as_str(), step.depth))
        .collect();
    assert_eq!(
        steps,
        [
            ("abilities/test/list", 0),
            ("abilities/test/mark", 1),
            ("abilities/test/marked", 1)
        ]
    );
    assert_eq!(ran.outcome(), Some(&Outcome::Ran));
    // The list is not held; what it applied is, each in map f1 with the hit's source.
    assert_eq!(
        rig.held(mob),
        [prefab_key(MARK), prefab_key("abilities/test/marked")]
    );
    let adds: Vec<(EffectMap, bool, Option<i64>, EntityId)> = to(&ran.events, 1)
        .into_iter()
        .map(|event| match event {
            WorldEvent::EffectAdded {
                map,
                transient,
                source,
                caster,
                ..
            } => (*map, *transient, *source, *caster),
            other => panic!("{other:?}"),
        })
        .collect();
    // `marked` carries `transient` in its prefab already: the add does not write it again.
    assert_eq!(
        adds,
        [
            (EffectMap::F1, true, Some(77), alice),
            (EffectMap::F1, false, Some(77), alice)
        ]
    );
    // A hit's own effect lands in map f0 without the tag.
    rig.tick_effects(1_040);
    let hit = rig.apply(mob, alice, None, MARK, Via::Hit, 1_100);
    assert!(matches!(
        to(&hit.events, 1)[0],
        WorldEvent::EffectAdded {
            map: EffectMap::F0,
            transient: false,
            source: None,
            ..
        }
    ));
    assert!(!rig.effects().get(added(hit.outcome())).unwrap().transient);
}

#[test]
fn an_effects_mods_on_a_players_sheet_come_and_go_with_it_under_its_source() {
    let mut shield = prefab(
        "abilities/test/ward",
        0x106,
        base(6.0),
        EffectDetail::Shield {
            stats: StatEffect {
                modifiers: vec![
                    modifier(8, op::ADD, 50.0, "testward"),
                    modifier(15, op::MULTIPLY, 5.0, "testward"),
                ],
                holder_is_source: false,
            },
            shield: Shield {
                uses: -1,
                threshold: 0.0,
                field_6: String::new(),
                field_7: -1.0,
                consumed: false,
                field_11: false,
                clamp_min: 0.0,
                clamp_max: 0.0,
                min_distance: 0,
                max_distance: 0,
            },
        },
    );
    shield = tagged(shield, &["transient"]);
    let mut rig = Rig::new([shield, snare(SNARE, 1.0, 0.5)]);
    let alice = rig.join(1);
    rig.join(2);
    let sheet = |rig: &Rig| rig.registry.stats(SessionId(1)).unwrap().clone();
    let before = sheet(&rig);
    let applied = rig.apply(
        alice,
        alice,
        Some(900),
        "abilities/test/ward",
        Via::Applier,
        0,
    );
    let id = added(applied.outcome());
    for session in [1, 2] {
        let told = to(&applied.events, session);
        assert!(
            matches!(told[0], WorldEvent::EffectAdded { holder, transient: false, .. } if *holder == alice)
        );
        let WorldEvent::EffectStatsChanged {
            player,
            effect,
            source,
            change,
        } = told[1]
        else {
            panic!("{told:?}");
        };
        assert_eq!((*player, *effect, *source), (alice, id, id));
        assert_eq!(change.added.len(), 2);
        assert!(change.removed.is_empty());
        assert_eq!(change.size, before.modifiers().len() + 2);
    }
    let warded = sheet(&rig);
    assert_eq!(warded.value(8), before.value(8) + 50.0);
    assert_eq!(warded.value(15), before.value(15) * 5.0);
    // Its end takes them away again.
    let ended = rig.tick_effects(6_040);
    let told = to(&ended, 2);
    assert!(matches!(told[0], WorldEvent::EffectRemoved { effect, .. } if *effect == id));
    let WorldEvent::EffectStatsChanged { change, .. } = told[1] else {
        panic!("{told:?}");
    };
    assert_eq!(change.removed.len(), 2);
    assert_eq!(change.size, before.modifiers().len());
    assert_eq!(sheet(&rig).values(), before.values());
    // A snare's mods take the holder as their source (s1.f9).
    let snared = rig.apply(alice, alice, None, SNARE, Via::Hit, 7_000);
    assert!(matches!(
        to(&snared.events, 1)[1],
        WorldEvent::EffectStatsChanged { source, .. } if *source == alice
    ));
}

#[test]
fn an_effects_equal_mods_go_on_a_players_sheet_plainly_not_merged() {
    // Each names its source entity, which the adder's merge leaves alone (FACT `FUN_1408f17e0`).
    let twice = stats(
        "abilities/test/twice",
        1.0,
        vec![modifier(8, op::ADD, 5.0, "testtwice"); 2],
        false,
    );
    let mut rig = Rig::new([twice]);
    let alice = rig.join(1);
    let before = rig.registry.stats(SessionId(1)).unwrap().value(8);
    let applied = rig.apply(alice, alice, None, "abilities/test/twice", Via::Applier, 0);
    let WorldEvent::EffectStatsChanged { change, .. } = to(&applied.events, 1)[1] else {
        panic!("{:?}", applied.events);
    };
    assert_eq!(change.added.len(), 2);
    assert_eq!(
        rig.registry.stats(SessionId(1)).unwrap().value(8),
        before + 10.0
    );
}

// intercepts

const SPAWNER: &str = "abilities/test/shard_spawner";
const COUNTER_1: &str = "abilities/test/shard_counter_1";
const COUNTER_2: &str = "abilities/test/shard_counter_2";
const STUN: &str = "abilities/test/shard_stun";
const GUARD: &str = "abilities/test/shard_stun_guard";
const BLAST: &str = "abilities/test/shard_blast_spawner";
const SHARD_SNARE: &str = "abilities/test/shard_snare";

/// The iceshards chain's shape (the note's section 2.1) under made-up paths and numbers: a 0x5C
/// applying a counter, a stun, the stun's guard and a snare; two counters that each turn the next
/// spawner from their caster into what follows; a guard that blocks the stun for ever; a spawner
/// of an explosion.
fn shard_chain() -> Vec<Prefab> {
    let stun = prefab(
        STUN,
        0x1E4,
        base(1.0),
        EffectDetail::Stun(Stun {
            freezes_animation: true,
            field_3: false,
        }),
    );
    vec![
        applier(SPAWNER, &[COUNTER_1, STUN, GUARD, SHARD_SNARE]),
        intercept(COUNTER_1, 5.0, 1, true, true, &[(COUNTER_2, SPAWNER)]),
        intercept(COUNTER_2, 5.0, 1, true, true, &[(BLAST, SPAWNER)]),
        unique(stun),
        unique(intercept(GUARD, NEVER, 1, false, false, &[("", STUN)])),
        immune(spawner(BLAST), &["testpinata"]),
        refreshable(snare(SHARD_SNARE, 5.0, 0.5), true),
        tagged(bare("abilities/test/pinata", NEVER), &["testpinata"]),
    ]
}

/// The outcomes of `application` by prefab, short paths.
fn outcomes(application: &Application) -> Vec<(String, Outcome)> {
    application
        .steps
        .iter()
        .map(|step| {
            let short = step.prefab.trim_start_matches("abilities/test/").to_owned();
            let outcome = match &step.outcome {
                // Ids differ by run; keep their kind.
                Outcome::Added(_) => Outcome::Added(EntityId(0)),
                Outcome::Refreshed(_) => Outcome::Refreshed(EntityId(0)),
                Outcome::Intercepted { into, blocked, .. } => Outcome::Intercepted {
                    by: EntityId(0),
                    into: into
                        .as_ref()
                        .map(|into| into.trim_start_matches("abilities/test/").to_owned()),
                    blocked: *blocked,
                },
                other => other.clone(),
            };
            (short, outcome)
        })
        .collect()
}

fn ok(name: &str) -> (String, Outcome) {
    (name.to_owned(), Outcome::Added(EntityId(0)))
}

fn caught(name: &str, into: Option<&str>) -> (String, Outcome) {
    (
        name.to_owned(),
        Outcome::Intercepted {
            by: EntityId(0),
            into: into.map(str::to_owned),
            blocked: true,
        },
    )
}

#[test]
fn the_iceshards_chain_stuns_once_ever_turns_the_third_hit_into_the_explosion_and_starts_again() {
    let mut rig = Rig::new(shard_chain());
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mob = rig.mob(1);
    // One hit every 1.2 s, each from its own bullet (source: its id + 1), the effects ticked
    // between them.
    let hit = |rig: &mut Rig, caster: EntityId, n: u64| {
        let at = (n - 1) * 1_200;
        rig.tick_effects(at.saturating_sub(100));
        rig.apply(mob, caster, Some(1_000 + n as i64), SPAWNER, Via::Hit, at)
    };
    let first = hit(&mut rig, alice, 1);
    assert_eq!(
        outcomes(&first),
        [
            ("shard_spawner".to_owned(), Outcome::Ran),
            ok("shard_counter_1"),
            ok("shard_stun"),
            ok("shard_stun_guard"),
            ok("shard_snare"),
        ]
    );
    // The server-only kinds are told nothing: the stun's and the snare's adds and their mods go
    // out, the stun's `stuneffect` and its AI bit with it.
    let told: Vec<&str> = to(&first.events, 2)
        .into_iter()
        .map(|event| match event {
            WorldEvent::EffectAdded { prefab, .. } => prefab.as_str(),
            WorldEvent::MobSheetChanged { .. } => "sheet",
            WorldEvent::MobAiFlags { .. } => "stunned",
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        told,
        [
            prefab_key(STUN).as_str(),
            "sheet",
            "stunned",
            prefab_key(SHARD_SNARE).as_str(),
            "sheet"
        ]
    );
    // Hit 2: the counter turns the spawner into the second counter and goes; nothing is told.
    let second = hit(&mut rig, alice, 2);
    assert_eq!(
        outcomes(&second),
        [
            caught("shard_spawner", Some("shard_counter_2")),
            ok("shard_counter_2")
        ]
    );
    assert!(second.events.is_empty());
    assert!(!rig.held(mob).contains(&prefab_key(COUNTER_1)));
    // Bob's hit meanwhile is not Alice's counter's: his spawner runs, and the guard, which takes
    // every caster's stun, blocks it.
    let bobs = rig.apply(mob, bob, Some(5_000), SPAWNER, Via::Hit, 1_300);
    assert_eq!(
        outcomes(&bobs),
        [
            ("shard_spawner".to_owned(), Outcome::Ran),
            ok("shard_counter_1"),
            caught("shard_stun", None),
            (
                "shard_stun_guard".to_owned(),
                Outcome::Refused(Refusal::Unique)
            ),
            ok("shard_snare"),
        ]
    );
    // Hit 3: the second counter turns it into the explosion's spawner, which asks for its spawn.
    let third = hit(&mut rig, alice, 3);
    assert_eq!(
        outcomes(&third),
        [
            caught("shard_spawner", Some("shard_blast_spawner")),
            ("shard_blast_spawner".to_owned(), Outcome::Spawn),
        ]
    );
    assert_eq!(
        third.spawns,
        [SpawnRequest {
            prefab: prefab_key(BLAST),
            holder: mob,
            caster: alice,
            source: Some(1_003),
        }]
    );
    // Hit 4 starts again: a new counter, the stun blocked for ever, the snare refreshed.
    let fourth = hit(&mut rig, alice, 4);
    assert_eq!(
        outcomes(&fourth),
        [
            ("shard_spawner".to_owned(), Outcome::Ran),
            ok("shard_counter_1"),
            caught("shard_stun", None),
            (
                "shard_stun_guard".to_owned(),
                Outcome::Refused(Refusal::Unique)
            ),
            ("shard_snare".to_owned(), Outcome::Refreshed(EntityId(0))),
        ]
    );
    // Hits 5 and 6 as 2 and 3.
    assert_eq!(
        outcomes(&hit(&mut rig, alice, 5))[0],
        caught("shard_spawner", Some("shard_counter_2"))
    );
    assert_eq!(hit(&mut rig, alice, 6).spawns.len(), 1);
    // The stun landed once in the six hits and Bob's.
    for application in [&first, &second, &bobs, &third, &fourth] {
        let stuns = application
            .steps
            .iter()
            .filter(|step| step.prefab == prefab_key(STUN))
            .filter(|step| matches!(step.outcome, Outcome::Added(_)))
            .count();
        assert_eq!(stuns, usize::from(std::ptr::eq(application, &first)));
    }
}

#[test]
fn a_holder_immune_to_the_explosion_spawner_gets_no_spawn() {
    let mut rig = Rig::new(shard_chain());
    let alice = rig.join(1);
    let pinata = rig.mob(1);
    // The holder's tag stands in an effect it holds.
    rig.apply(pinata, alice, None, "abilities/test/pinata", Via::Hit, 0);
    for n in 1..=3 {
        let third = rig.apply(pinata, alice, Some(n), SPAWNER, Via::Hit, n as u64 * 100);
        if n == 3 {
            assert_eq!(
                outcomes(&third)[1],
                (
                    "shard_blast_spawner".to_owned(),
                    Outcome::Refused(Refusal::Immune("testpinata".into()))
                )
            );
            assert!(third.spawns.is_empty());
        }
    }
}

#[test]
fn an_intercept_of_mode_0_or_5_lets_the_original_through_as_well() {
    let echo = intercept(
        "abilities/test/echo",
        5.0,
        0,
        false,
        false,
        &[("abilities/test/echoed", MARK)],
    );
    let deaf = intercept(
        "abilities/test/deaf",
        5.0,
        2,
        false,
        false,
        &[("", "abilities/test/other")],
    );
    let fives = intercept(
        "abilities/test/fives",
        5.0,
        5,
        false,
        false,
        &[("abilities/test/fived", "abilities/test/five")],
    );
    let mut rig = Rig::new([
        echo,
        deaf,
        fives,
        bare(MARK, 1.0),
        bare("abilities/test/echoed", 1.0),
        bare("abilities/test/other", 1.0),
        bare("abilities/test/five", 1.0),
        bare("abilities/test/fived", 1.0),
    ]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let echo_id = added(
        rig.apply(mob, alice, None, "abilities/test/echo", Via::Hit, 0)
            .outcome(),
    );
    rig.apply(mob, alice, None, "abilities/test/deaf", Via::Hit, 0);
    let struck = rig.apply(mob, alice, None, MARK, Via::Hit, 10);
    assert_eq!(
        struck.steps[0].outcome,
        Outcome::Intercepted {
            by: echo_id,
            into: Some(prefab_key("abilities/test/echoed")),
            blocked: false,
        }
    );
    assert!(matches!(struck.steps[1].outcome, Outcome::Added(_)));
    assert_eq!(struck.steps[1].prefab, prefab_key("abilities/test/echoed"));
    assert!(matches!(struck.outcome(), Some(Outcome::Added(_))));
    // Both are held, and the intercept stays: its flag does not remove it.
    let held = rig.held(mob);
    for path in [MARK, "abilities/test/echoed", "abilities/test/echo"] {
        assert!(held.contains(&prefab_key(path)), "{held:?}");
    }
    // Mode 2 intercepts nothing.
    added(
        rig.apply(mob, alice, None, "abilities/test/other", Via::Hit, 20)
            .outcome(),
    );
    // Mode 5 catches as mode 0 does, and blocks nothing.
    let fives = added(
        rig.apply(mob, alice, None, "abilities/test/fives", Via::Hit, 30)
            .outcome(),
    );
    let five = rig.apply(mob, alice, None, "abilities/test/five", Via::Hit, 40);
    assert_eq!(
        five.steps[0].outcome,
        Outcome::Intercepted {
            by: fives,
            into: Some(prefab_key("abilities/test/fived")),
            blocked: false,
        }
    );
    assert_eq!(five.steps[1].prefab, prefab_key("abilities/test/fived"));
    assert!(matches!(five.steps[1].outcome, Outcome::Added(_)));
    assert!(matches!(five.outcome(), Some(Outcome::Added(_))));
    assert!(rig.held(mob).contains(&prefab_key("abilities/test/five")));
}

#[test]
fn an_apply_stops_after_max_steps_when_its_content_loops() {
    // A 0x5C that lists itself three times would reach 3^9 prefabs by depth alone.
    let looping = applier("abilities/test/loop", &["abilities/test/loop"; 3]);
    let mut rig = Rig::new([looping]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let ran = rig.apply(mob, alice, None, "abilities/test/loop", Via::Hit, 0);
    // The cap, and at most the siblings still to come at each depth, each refused.
    let bound = MAX_STEPS + 3 * (usize::from(MAX_DEPTH) + 2);
    assert!(ran.steps.len() <= bound, "{}", ran.steps.len());
    assert!(
        ran.steps
            .iter()
            .any(|step| step.outcome == Outcome::Refused(Refusal::TooDeep))
    );
    assert!(rig.effects().is_empty());
}

#[test]
fn an_effect_tagged_not_interceptable_passes_an_intercept() {
    let guard = intercept(
        "abilities/test/guard",
        NEVER,
        1,
        false,
        false,
        &[("", "abilities/test/sly"), ("", MARK)],
    );
    let sly = tagged(bare("abilities/test/sly", 1.0), &["NotInterceptable"]);
    let mut rig = Rig::new([guard, sly, bare(MARK, 1.0)]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    rig.apply(mob, alice, None, "abilities/test/guard", Via::Hit, 0);
    let sly = rig.apply(mob, alice, None, "abilities/test/sly", Via::Hit, 10);
    assert_eq!(sly.steps.len(), 1);
    added(sly.outcome());
    assert!(matches!(
        rig.apply(mob, alice, None, MARK, Via::Hit, 10).outcome(),
        Some(Outcome::Intercepted {
            blocked: true,
            into: None,
            ..
        })
    ));
}

// mobs

#[test]
fn a_snare_on_a_shooting_mob_keeps_the_sheets_count_right() {
    let mut rig = Rig::new([snare(SNARE, 2.0, 0.5)]);
    let alice = rig.join(1);
    let fly = rig.mobs(
        1,
        MobSeed::new("testfly", Data::builtin(), 1000.0)
            .with_attack(MobAttack::Ranged(firefly_attack())),
        1,
    )[0];
    // The slows as the player is told them: the activation's walking slow, then each change;
    // each slow's event counts the slows then on and the snare's entry while it holds.
    let (mut walking, mut casting) = (true, false);
    let mut slows_told = 0;
    let mut follow =
        |events: &[Outgoing], effects: usize, walking: &mut bool, casting: &mut bool| {
            for event in to(events, 1) {
                let size = match event {
                    WorldEvent::MobState { state, .. } => {
                        match state {
                            crate::mobs::MobState::Chase { .. } => *walking = false,
                            crate::mobs::MobState::GiveUp => *walking = true,
                            _ => {}
                        }
                        None
                    }
                    WorldEvent::MobHit { provoked: true, .. } => {
                        *walking = false;
                        None
                    }
                    WorldEvent::MobPace { slow, size, .. } => {
                        *walking = slow.is_some();
                        Some(*size)
                    }
                    WorldEvent::MobCast { slow, size, .. } => {
                        *casting = slow.is_some();
                        Some(*size)
                    }
                    _ => None,
                };
                if let Some(size) = size {
                    slows_told += 1;
                    assert_eq!(
                        size,
                        usize::from(*walking) + usize::from(*casting) + effects,
                        "{event:?}"
                    );
                }
            }
        };
    let sheet_len = |rig: &Rig| {
        rig.registry
            .instance(rig.world)
            .unwrap()
            .mob_sheet(fly)
            .unwrap()
            .len()
    };
    let mut snared = None;
    let mut sizes = Vec::new();
    let mut cast_ended_while_snared = false;
    for ms in (40..=4_000).step_by(40) {
        let events = rig.registry.tick(rig.at(ms));
        let was_casting = casting;
        // A snare's end comes at the tick's start, before the mob's slows.
        let effects = usize::from(rig.effects().on(fly).next().is_some());
        follow(&events, effects, &mut walking, &mut casting);
        for event in to(&events, 1) {
            if let WorldEvent::MobSheetChanged { mob, change } = event {
                assert_eq!(*mob, fly);
                sizes.push(change.size);
            }
        }
        assert_eq!(
            sheet_len(&rig),
            usize::from(walking) + usize::from(casting) + effects,
            "at {ms} ms"
        );
        if snared.is_none() && casting {
            let applied = rig.apply(fly, alice, None, SNARE, Via::Hit, ms);
            snared = Some(added(applied.outcome()));
            let told = to(&applied.events, 1);
            let WorldEvent::MobSheetChanged { change, .. } = told[1] else {
                panic!("{told:?}");
            };
            assert_eq!(change.added[0].0, FIRST_EFFECT_KEY);
            // The snare's mods name the holder as their source (s1.f9).
            assert_eq!(change.added[0].1.source, fly.0 as i64);
            assert_eq!(change.size, usize::from(walking) + 2);
            sizes.push(change.size);
        }
        if snared.is_some() && was_casting && !casting && effects == 1 {
            cast_ended_while_snared = true;
        }
    }
    assert!(snared.is_some(), "the fly shot");
    assert!(cast_ended_while_snared);
    assert!(slows_told > 2, "{slows_told}");
    // Its add and its end, each counted with the slows then on.
    assert_eq!(sizes.len(), 2, "{sizes:?}");
}

#[test]
fn an_effects_mods_on_a_mob_take_the_holder_or_the_effect_as_their_source() {
    let weaken = stats(
        "abilities/test/weaken",
        2.0,
        vec![modifier(11, op::ADD, 0.5, "testweaken")],
        false,
    );
    let mut rig = Rig::new([snare(SNARE, 2.0, 0.5), weaken]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let source_of = |application: &Application| {
        let told = to(&application.events, 1);
        let WorldEvent::MobSheetChanged { change, .. } = told[1] else {
            panic!("{told:?}");
        };
        change
            .added
            .iter()
            .map(|(_, entry)| entry.source)
            .collect::<Vec<_>>()
    };
    // The snare's s1.f9: the holder.
    let snared = rig.apply(mob, alice, None, SNARE, Via::Hit, 0);
    assert_eq!(source_of(&snared), [mob.0 as i64]);
    // Without it, the effect.
    let weakened = rig.apply(mob, alice, None, "abilities/test/weaken", Via::Hit, 0);
    let id = added(weakened.outcome());
    assert_eq!(source_of(&weakened), [id.0 as i64]);
    let sheet = rig.view().mob_sheet(mob).unwrap();
    let key = sheet.effect_keys(id)[0];
    assert_eq!(sheet.entries()[&key].source, id.0 as i64);
}

#[test]
fn a_provoking_hit_takes_the_walking_slow_off_the_mobs_sheet() {
    let mut rig = Rig::new([]);
    rig.join(1);
    let mob = rig.mob(1);
    let walks = |rig: &Rig| {
        rig.view()
            .mob_sheet(mob)
            .unwrap()
            .entries()
            .contains_key(&WALK_SLOW_KEY)
    };
    assert!(walks(&rig));
    // The idle mob is hurt into its chase with no state of its own told: the hit carries it.
    let struck = rig
        .registry
        .strike(SessionId(1), Strike::Ability, None, rig.at(10), &|_| true)
        .unwrap();
    assert!(
        to(&struck.events, 1).iter().any(|event| matches!(
            event,
            WorldEvent::MobHit { mob: hit, provoked: true, died: false, .. } if *hit == mob
        )),
        "{:?}",
        struck.events
    );
    assert!(!walks(&rig));
}

#[test]
fn a_snared_mob_walks_slower_by_its_multiplier_and_at_full_speed_after_the_snare_ends() {
    let mut rig = Rig::new([snare(SNARE, 1.0, 0.5)]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // Alice steps away: the mob chases her at its full speed.
    let here = rig
        .registry
        .instance(rig.world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    rig.registry
        .move_player(
            SessionId(1),
            Position::new(here.x - 8.0, here.y, here.z),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
    let speeds = |events: &[Outgoing]| -> Vec<f32> {
        to(events, 1)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::MobMoved { velocity, .. } => Some(ground_speed(*velocity)),
                _ => None,
            })
            .collect()
    };
    let mut before = Vec::new();
    for ms in (40..=480).step_by(40) {
        before.extend(speeds(&rig.registry.tick(rig.at(ms))));
    }
    assert!(
        before
            .iter()
            .any(|speed| (speed - chase_speed()).abs() < 1e-3),
        "{before:?}"
    );
    rig.apply(mob, alice, None, SNARE, Via::Hit, 500);
    let mut snared = Vec::new();
    for ms in (520..=1_480).step_by(40) {
        snared.extend(speeds(&rig.registry.tick(rig.at(ms))));
    }
    assert!(!snared.is_empty());
    for speed in &snared {
        assert!((speed - chase_speed() * 0.5).abs() < 1e-3, "{snared:?}");
    }
    // The snare ends at 1.5 s: the tick past it ends it, and the mob runs on at its full speed.
    let after = speeds(&rig.registry.tick(rig.at(1_520)));
    assert_eq!(after.len(), 1, "{after:?}");
    assert!((after[0] - chase_speed()).abs() < 1e-3);
}

#[test]
fn a_mobs_death_drops_its_effects_without_events() {
    let mut rig = Rig::new([snare(SNARE, 5.0, 0.5), bare(MARK, 5.0)]);
    let alice = rig.join(1);
    let mob = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1.0), 1)[0];
    rig.apply(mob, alice, None, SNARE, Via::Hit, 0);
    rig.apply(mob, alice, None, MARK, Via::Applier, 0);
    assert_eq!(rig.effects().on(mob).count(), 2);
    let struck = rig
        .registry
        .strike(SessionId(1), Strike::Ability, None, rig.at(100), &|_| true)
        .unwrap();
    assert!(
        to(&struck.events, 1).iter().any(|event| matches!(
            event,
            WorldEvent::MobHit { mob: hit, died: true, .. } if *hit == mob
        )),
        "{:?}",
        struck.events
    );
    // Nothing more lands on it, and its effects go at the next tick, telling nothing.
    assert_eq!(
        rig.apply(mob, alice, None, MARK, Via::Hit, 110).outcome(),
        Some(&Outcome::Refused(Refusal::NoHolder))
    );
    assert!(rig.tick_effects(140).is_empty());
    assert_eq!(rig.effects().on(mob).count(), 0);
    let sheet = rig
        .registry
        .instance(rig.world)
        .unwrap()
        .mob_sheet(mob)
        .unwrap()
        .clone();
    assert!(sheet.entries().keys().all(|key| *key < FIRST_EFFECT_KEY));
}

#[test]
fn an_ability_entity_holds_effects_once_told_and_its_0x11a_asks_for_its_spawn() {
    let mut haste = stats(
        "abilities/test/haste",
        1.0,
        vec![modifier(8, op::ADD, 50.0, "testhaste")],
        false,
    );
    if let Some(effect) = &mut haste.effect {
        effect.base.player_factor = 0.5;
    }
    let mut rig = Rig::new([spawner(BLAST), bare(MARK, NEVER), haste]);
    let alice = rig.join(1);
    rig.join(2);
    // The impact entity: an id of the registry's counter, neither a player nor a mob.
    let impact = rig.instance().ids().next();
    assert_eq!(
        rig.apply(impact, alice, Some(7), BLAST, Via::Applier, 0)
            .outcome(),
        Some(&Outcome::Refused(Refusal::NoHolder))
    );
    rig.hold(impact);
    let spawned = rig.apply(impact, alice, Some(7), BLAST, Via::Applier, 10);
    assert_eq!(spawned.outcome(), Some(&Outcome::Spawn));
    assert_eq!(
        spawned.spawns,
        [SpawnRequest {
            prefab: prefab_key(BLAST),
            holder: impact,
            caster: alice,
            source: Some(7),
        }]
    );
    assert!(spawned.events.is_empty());
    // It holds what it is given, every player told of it.
    let marked = rig.apply(impact, alice, None, MARK, Via::Applier, 10);
    let mark = added(marked.outcome());
    for session in [1, 2] {
        assert!(matches!(
            to(&marked.events, session)[..],
            [WorldEvent::EffectAdded { holder, effect, .. }] if *holder == impact && *effect == mark
        ));
    }
    // A stat effect's mods go nowhere: its add alone is told. Its duration takes no f7.
    let hasted = rig.apply(
        impact,
        alice,
        None,
        "abilities/test/haste",
        Via::Applier,
        10,
    );
    assert_eq!(to(&hasted.events, 1).len(), 1);
    let haste_id = added(hasted.outcome());
    assert_eq!(
        rig.effects().get(haste_id).unwrap().end,
        Some(rig.at(1_010))
    );
    // The ticks keep it, and end what is due, as on any holder.
    assert!(rig.tick_effects(500).is_empty());
    let ended = rig.tick_effects(1_040);
    assert!(matches!(
        to(&ended, 1)[..],
        [WorldEvent::EffectRemoved { effect, .. }] if *effect == haste_id
    ));
    assert_eq!(rig.held(impact), [prefab_key(MARK)]);
    // Its removal drops what it holds, telling nothing, and it holds no more.
    rig.despawn(impact);
    assert!(rig.effects().is_empty());
    assert!(rig.tick_effects(1_100).is_empty());
    assert_eq!(
        rig.apply(impact, alice, None, MARK, Via::Applier, 1_200)
            .outcome(),
        Some(&Outcome::Refused(Refusal::NoHolder))
    );
}

// the lifecycle

#[test]
fn a_players_death_ends_its_effects_with_their_removals() {
    let mut rig = Rig::new([stats(
        "abilities/test/haste",
        NEVER,
        vec![modifier(8, op::ADD, 50.0, "testhaste")],
        false,
    )]);
    let alice = rig.join(1);
    rig.join(2);
    let id = added(
        rig.apply(
            alice,
            alice,
            Some(900),
            "abilities/test/haste",
            Via::Applier,
            0,
        )
        .outcome(),
    );
    // The second player's lethal hits in a PvP hub, a save and, a hit window on, a death at 50 ms.
    pvp(&mut rig.registry, &mut rig.store, rig.world);
    let lethal = flat_hit(1_000_000);
    let now = rig.at(50);
    let window = Data::builtin().tuning().combat.hit_window;
    for at in [now - window, now] {
        rig.registry
            .strike(SessionId(2), Strike::Ability, Some(&lethal), at, &|_| true)
            .unwrap();
    }
    let ended = rig.tick_effects(80);
    for session in [1, 2] {
        let told = to(&ended, session);
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(matches!(told[0], WorldEvent::EffectRemoved { effect, .. } if *effect == id));
        assert!(
            matches!(told[1], WorldEvent::EffectStatsChanged { change, .. } if change.removed.len() == 1)
        );
    }
    assert!(rig.effects().is_empty());
    // A dead player takes none.
    assert_eq!(
        rig.apply(
            alice,
            alice,
            None,
            "abilities/test/haste",
            Via::Applier,
            100
        )
        .outcome(),
        Some(&Outcome::Refused(Refusal::NoHolder))
    );
}

#[test]
fn a_world_change_drops_the_players_effects_and_its_next_world_takes_its_stats_without_them() {
    let mut rig = Rig::new([stats(
        "abilities/test/haste",
        NEVER,
        vec![
            modifier(8, op::ADD, 50.0, "testhaste"),
            modifier(2, op::MULTIPLY, 2.0, "testhaste"),
            // The rig's players have no HealthRegen, without which none comes back.
            modifier(4, op::ADD, 10.0, "testhaste"),
        ],
        false,
    )]);
    let alice = rig.join(1);
    rig.join(2);
    let before = rig.registry.stats(SessionId(1)).unwrap().values();
    let health = |rig: &Rig| rig.registry.player_health(SessionId(1)).unwrap();
    let unhasted = health(&rig).max;
    rig.apply(alice, alice, None, "abilities/test/haste", Via::Applier, 0);
    assert_ne!(rig.registry.stats(SessionId(1)).unwrap().values(), before);
    // The doubled maximum health, and the health regenerated up to it.
    assert!((health(&rig).max - 2.0 * unhasted).abs() < 1e-6);
    let period = rig.registry.content().data.tuning().combat.regen_period;
    let full = (1..=200u32).any(|tick| {
        let events = rig.registry.tick(rig.t0 + period * tick);
        events.iter().any(|out| {
            matches!(
                out.event,
                WorldEvent::HealthRegenerated { entity, full: true, .. } if entity == alice
            )
        })
    });
    assert!(full);
    rig.registry
        .create_world(&mut rig.store, "adventure-1", WorldKind::Adventure, Some(7))
        .unwrap();
    let decision = rig
        .registry
        .request_world_change(
            &mut rig.store,
            SessionId(1),
            &WorldTarget::Name("adventure-1".into()),
        )
        .unwrap();
    let outcome = rig.registry.transfer(&mut rig.store, &decision).unwrap();
    // The hub's players saw the player go, and no removal.
    assert!(
        outcome
            .departure
            .events
            .iter()
            .all(|out| !matches!(out.event, WorldEvent::EffectRemoved { .. }))
    );
    assert!(rig.effects().is_empty());
    let stats = rig.registry.stats(SessionId(1)).unwrap();
    assert_eq!(stats.values(), before);
    // Its health comes within the maximum its stats give without the effect.
    let after = health(&rig);
    assert!((after.max - unhasted).abs() < 1e-6);
    assert!((after.now - unhasted).abs() < 1e-6);
    assert!(
        rig.registry
            .instance(decision.to)
            .unwrap()
            .effects()
            .is_empty()
    );
}

/// The client predicts a player's health between the server's updates by its own health tick
/// (FACT `FUN_1408c2810`): a second gives 0.1 × HealthRegen plus, with HealthRegen above 0, 0.005
/// × its most, each an f32 product, and a HealthRegen held at 0 gives nothing. Every update
/// trvd sends lands on that prediction, from the hit on, through a hold and up to the most.
#[test]
fn a_hurt_players_updates_land_on_its_clients_prediction_and_stand_while_its_regen_is_held_at_0() {
    let mut rig = Rig::new([
        stats(
            "abilities/test/regen",
            NEVER,
            vec![modifier(4, op::ADD, 250.0, "testregen")],
            true,
        ),
        stats(
            "abilities/test/still",
            2.0,
            vec![modifier(4, op::MULTIPLY, 0.0, "teststill")],
            true,
        ),
    ]);
    let alice = rig.join(1);
    rig.join(2);
    rig.apply(alice, alice, None, "abilities/test/regen", Via::Applier, 0);
    let regen = (rig.registry.stats(SessionId(1)).unwrap()).value(crate::stats::HEALTH_REGEN);
    let most = rig.registry.player_health(SessionId(1)).unwrap().max;
    assert_eq!((regen, most), (250.0, 1000.0));
    // The client's second: 25 + 5.
    let per_second = f64::from(regen * 0.1_f32) + f64::from(most.trunc() as f32 * 0.005_f32);
    assert_eq!(per_second, 30.0);
    // Its first tick starts its clock; Bob's 300 at once leaves it at 700.
    rig.registry.tick(rig.at(0));
    rig.hurt_by_bob(0);
    let hurt = rig.registry.player_health(SessionId(1)).unwrap().now;
    assert_eq!(hurt, 700.0);
    // Every tick of 40 ms for 14 s; the hold of HealthRegen × 0 from 2.2 s, for 2 s.
    let (mut updates, mut lifted, still) = (Vec::new(), None, "abilities/test/still");
    for ms in (40..=14_000).step_by(40) {
        if ms == 2_240 {
            rig.apply(alice, alice, None, still, Via::Applier, 2_200);
        }
        for event in to(&rig.registry.tick(rig.at(ms)), 1) {
            match event {
                WorldEvent::HealthRegenerated {
                    entity,
                    health,
                    full,
                } if *entity == alice => updates.push((ms, *health, *full)),
                WorldEvent::EffectRemoved { holder, .. } if *holder == alice => lifted = Some(ms),
                _ => {}
            }
        }
    }
    let lifted = lifted.expect("the hold ended");
    assert_eq!(lifted, 4_240, "the first tick past its end");
    // Where the client is at `ms`: its regeneration ran from the hit to the hold and from the
    // hold's end, up to its most.
    let held = hurt + per_second * 2.2;
    let predicted = |ms: u64| {
        let ran = |from: u64, to: u64| to.saturating_sub(from) as f64 / 1000.0;
        (hurt + per_second * (ran(0, ms.min(2_200)) + ran(lifted, ms))).min(most)
    };
    assert!(updates.len() >= 8, "{updates:?}");
    for &(ms, health, full) in &updates {
        assert!(
            (health - predicted(ms)).abs() < 1e-6,
            "{ms} ms: {health} where the client is at {}",
            predicted(ms)
        );
        assert_eq!(full, health == most);
        // Nothing comes back while held.
        if (2_200..=lifted).contains(&ms) {
            assert!((health - held).abs() < 1e-6);
        }
    }
    // One update a regen period at most, the last the step to its most, then none.
    let period = rig.registry.content().data.tuning().combat.regen_period;
    let apart = |pair: &[(u64, f64, bool)]| pair[1].0 - pair[0].0 >= period.as_millis() as u64;
    assert!(updates.windows(2).all(apart));
    assert_eq!(updates.iter().filter(|update| update.2).count(), 1);
    assert_eq!(updates.last().map(|update| update.2), Some(true));
    assert_eq!(rig.registry.player_health(SessionId(1)).unwrap().now, most);
}

// intercepts at a removal, and class-bound effects

/// The prefabs of the adds among `events` to `session`.
fn adds_to(events: &[Outgoing], session: u64) -> Vec<&str> {
    let adds = adds(&to(events, session));
    adds.into_iter().map(|(_, prefab)| prefab).collect()
}

/// Whether `events` tell `session` of a refresh of `effect`, else of its end.
fn tells(events: &[Outgoing], session: u64, effect: EntityId, refresh: bool) -> bool {
    to(events, session).iter().any(|event| match event {
        WorldEvent::EffectRefreshed { effect: e, .. } => refresh && *e == effect,
        WorldEvent::EffectRemoved { effect: e, .. } => !refresh && *e == effect,
        _ => false,
    })
}

/// A removal fires mode 2, a heal intercept stays, and a switch ends old class effects.
#[test]
fn a_removal_fires_mode_2_a_heal_intercept_stays_and_a_switch_ends_the_old_class_effects() {
    let clear = Remove {
        paths: vec!["wing".into()],
        tags: Vec::new(),
    };
    let mut bound = bare("bound", NEVER);
    let class = Some(5);
    bound.owner_check = Some(OwnerCheck {
        range: 0.0,
        class,
        with_owner: false,
    });
    let mut healer = intercept("healer", NEVER, 1, false, false, &[("heal18", "heal5")]);
    if let Some(EffectDetail::Intercept(catch)) = healer.effect.as_mut().map(|e| &mut e.detail) {
        catch.sourced = true;
    }
    // It shows a particle effect, which would tell any other server-only kind.
    let mut catch = intercept("catch", NEVER, 2, false, false, &[("tail", "wing")]);
    catch.components.push(0x2C);
    let mut rig = Rig::new([
        catch,
        intercept("once", NEVER, 2, false, true, &[("tail", "spark")]),
        intercept("dud", NEVER, 2, false, true, &[("none", "spark")]),
        intercept("own", NEVER, 1, true, false, &[("", "mark")]),
        prefab("clear", 0x2F6, base(NEVER), EffectDetail::Remove(clear)),
        bare("wing", 2.0),
        refreshable(bare("tail", 4.0), false),
        bare("spark", 1.0),
        bare("mark", NEVER),
        bound,
        healer,
        heal("heal5", 0.05),
        heal("heal18", 0.18),
    ]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let put = |rig: &mut Rig, (holder, caster), path, ms| {
        rig.apply(holder, caster, None, path, Via::Hit, ms).events
    };
    let (own, bobs) = ((alice, alice), (alice, bob));
    // At the wing's expiry its tail comes; the intercept itself is told to no one.
    assert!(put(&mut rig, own, "catch", 0).is_empty());
    put(&mut rig, own, "wing", 0);
    let expired = rig.tick_effects(2_100);
    assert_eq!(adds_to(&expired, 2), ["tail"]);
    let tail = *rig.effects().on(alice).last().map(|tail| &tail.id).unwrap();
    // A second wing's 0x2F6 refreshes the tail, one copy, to 4 s after that removal.
    put(&mut rig, own, "wing", 3_000);
    let cleared = put(&mut rig, own, "clear", 3_100);
    assert!(adds_to(&cleared, 2).is_empty() && tells(&cleared, 2, tail, true));
    assert!(!tells(&rig.tick_effects(7_000), 2, tail, false));
    assert!(tells(&rig.tick_effects(7_200), 2, tail, false));
    // With f3 the intercept goes after its first fire, its entry refused or not.
    for path in ["once", "dud", "spark"] {
        put(&mut rig, (bob, bob), path, 8_000);
    }
    assert_eq!(adds_to(&rig.tick_effects(9_100), 1), ["tail"]);
    put(&mut rig, (bob, bob), "spark", 9_200);
    assert!(adds_to(&rig.tick_effects(10_300), 1).is_empty());
    assert_eq!(rig.held(bob), ["tail"]);
    // Without f3 the heal intercept turns each heal into the bigger one.
    put(&mut rig, own, "healer", 11_000);
    for ms in [11_100, 11_300] {
        assert_eq!(adds_to(&put(&mut rig, bobs, "heal5", ms), 2), ["heal18"]);
        rig.tick_effects(ms + 100);
    }
    // With f6 it catches its caster's effect alone.
    put(&mut rig, own, "own", 12_000);
    assert_eq!(adds_to(&put(&mut rig, bobs, "mark", 12_100), 2), ["mark"]);
    assert!(put(&mut rig, own, "mark", 12_200).is_empty());
    // A switch away from the class its 0x210 names ends the effect.
    let classes = &rig.registry.content().classes;
    let [knight, solarion] = ["knight", "solarion"].map(|key| classes.by_key(key).unwrap().id);
    rig.registry
        .set_class_blocks([(knight, 5), (solarion, 17)].into());
    put(&mut rig, own, "bound", 13_000);
    let bound = *rig
        .effects()
        .on(alice)
        .last()
        .map(|bound| &bound.id)
        .unwrap();
    let switched = rig
        .registry
        .switch_class(&mut rig.store, SessionId(1), solarion);
    assert!(tells(&switched.unwrap(), 2, bound, false));
    // A death ends the wing with its tail's intercept held, and no tail comes.
    put(&mut rig, own, "wing", 14_000);
    pvp(&mut rig.registry, &mut rig.store, rig.world);
    let lethal = flat_hit(1_000_000);
    let window = Data::builtin().tuning().combat.hit_window;
    for at in [rig.at(14_100) - window, rig.at(14_100)] {
        let strike = rig
            .registry
            .strike(SessionId(2), Strike::Ability, Some(&lethal), at, &|_| true);
        strike.unwrap();
    }
    assert!(adds_to(&rig.tick_effects(14_200), 2).is_empty());
    assert!(rig.held(alice).is_empty());
}

#[test]
fn an_effects_events_carry_its_start_on_the_instances_clock_and_its_casters_team() {
    let mut rig = Rig::new([bare(MARK, 1.0)]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // A mob's effect on a player: the mob's team; the host turns the start into its world clock.
    let applied = rig.apply(alice, mob, None, MARK, Via::Hit, 2_500);
    let WorldEvent::EffectAdded {
        start,
        team,
        next_tick,
        ..
    } = to(&applied.events, 1)[0]
    else {
        panic!("{:?}", applied.events);
    };
    assert_eq!((*start, *team, *next_tick), (rig.at(2_500), MOB_TEAM, None));
    let id = added(applied.outcome());
    assert_eq!(rig.effects().get(id).unwrap().start, rig.at(2_500));
}

// the heal

#[test]
fn each_heal_heals_once_up_to_the_most_by_its_caster_and_goes_at_the_next_tick() {
    let heal = HealingParameters {
        health_share: 0.25,
        ..HealingParameters::default()
    };
    let mut rig = Rig::new([prefab(
        MARK,
        0x1D6,
        base(NEVER),
        EffectDetail::Heal {
            heal,
            resets_save: false,
        },
    )]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.hurt_by_bob(10);
    let hurt = rig.registry.player_health(SessionId(1)).unwrap();
    let quarter = f64::from(0.25f32) * hurt.max;
    assert!((quarter..2.0 * quarter).contains(&(hurt.max - hurt.now)));
    // Three in one tick: each is added and told, the first heals a quarter, the second the rest,
    // the third nothing; the caster heals.
    let mut ids = Vec::new();
    let mut healed = Vec::new();
    for ms in [20, 20, 20] {
        let applied = rig.apply(alice, bob, None, MARK, Via::Applier, ms);
        ids.push(added(applied.outcome()));
        let told = to(&applied.events, 1);
        assert!(matches!(
            told[0],
            WorldEvent::EffectAdded {
                map: EffectMap::F1,
                ..
            }
        ));
        healed.extend(told[1..].iter().map(|event| match event {
            WorldEvent::Healed {
                target,
                healer,
                amount,
                ..
            } => (*target, *healer, *amount),
            other => panic!("{other:?}"),
        }));
    }
    let rest = hurt.max - hurt.now - quarter;
    assert_eq!(healed, [(alice, bob, quarter), (alice, bob, rest)]);
    let health = rig.registry.player_health(SessionId(1)).unwrap();
    assert_eq!(health.now, health.max);
    let gone: Vec<EntityId> = to(&rig.tick_effects(60), 1)
        .into_iter()
        .map(|event| match event {
            WorldEvent::EffectRemoved { effect, .. } => *effect,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(gone, ids);
}

// timers, requirements, held effects

/// A heal (0x1D6) of `share` of its target's most.
fn heal(path: &str, share: f32) -> Prefab {
    let heal = HealingParameters {
        health_share: share,
        ..HealingParameters::default()
    };
    prefab(
        path,
        0x1D6,
        base(NEVER),
        EffectDetail::Heal {
            heal,
            resets_save: false,
        },
    )
}

/// `prefab` for a holder whose power rank is between `low` and `high` by `mode` (0x1DE).
fn banded(mut prefab: Prefab, low: i64, high: i64, mode: i64) -> Prefab {
    prefab.requirements = Some(Requirements {
        conditions: vec![Condition::PowerRank { low, high, mode }],
        of_controller: false,
    });
    prefab
}

/// A periodic self-apply (0x13C) of `effect` every `period` seconds, first after one.
fn timer(path: &str, effect: &str, period: f32) -> Prefab {
    let periodic = Periodic {
        applies: by_holder(effect),
        period,
        always: true,
        at_once: false,
    };
    prefab(path, 0x13C, base(NEVER), EffectDetail::Periodic(periodic))
}

/// [`applier`] held for `duration`, its children removed at its end with `ends_children`, told
/// with an `icon`.
fn held_applier(
    path: &str,
    list: &[&str],
    duration: f32,
    ends_children: bool,
    icon: &str,
) -> Prefab {
    let mut held = applier(path, list);
    if let Some(Component {
        base,
        detail: EffectDetail::Apply(apply),
        ..
    }) = &mut held.effect
    {
        base.duration = duration;
        apply.held = true;
        apply.ends_children = ends_children;
        icon.clone_into(&mut apply.icon);
    }
    held
}

/// The adds among `events` to session 1 at `ms`: (ms, holder, prefab, map).
fn adds_at(ms: u64, events: &[Outgoing]) -> Vec<(u64, EntityId, String, EffectMap)> {
    to(events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::EffectAdded {
                holder,
                prefab,
                map,
                ..
            } => Some((ms, *holder, prefab.clone(), *map)),
            _ => None,
        })
        .collect()
}

/// A `setnone` gate holds on a holder without its tag and not on one
/// with it; one over a class not read never holds.
#[test]
fn a_setnone_gate_holds_while_its_holder_lacks_its_tag_and_never_over_a_class_not_read() {
    let gated = |path: &str, inner: Condition| {
        let mut gated = bare(path, 5.0);
        gated.requirements = Some(Requirements {
            conditions: vec![Condition::SetNone(vec![inner])],
            of_controller: false,
        });
        gated
    };
    let cooldown = tagged(bare("abilities/test/cd", 5.0), &["zq_cd"]);
    let nova = gated("abilities/test/nova", Condition::Tags(vec!["zq_cd".into()]));
    let blind = gated("abilities/test/blind", Condition::Other("ZoneTag".into()));
    let mut rig = Rig::new([cooldown, nova, blind]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let mut apply = |prefab: &str, ms| rig.apply(alice, mob, None, prefab, Via::Hit, ms);
    let refused = Some(&Outcome::Refused(Refusal::Requirements));
    assert_eq!(apply("abilities/test/blind", 0).outcome(), refused);
    added(apply("abilities/test/nova", 0).outcome());
    added(apply("abilities/test/cd", 10).outcome());
    assert_eq!(apply("abilities/test/nova", 20).outcome(), refused);
}

/// `prefab` gated by `conditions`, on its holder.
fn gated_by(mut prefab: Prefab, conditions: Vec<Condition>) -> Prefab {
    prefab.requirements = Some(Requirements {
        conditions,
        of_controller: false,
    });
    prefab
}

/// A 0x20C changing the pool [`SOULS`] by `amount`.
fn souls(path: &str, amount: f32) -> Prefab {
    let detail = EffectDetail::Fuel {
        kind: SOULS,
        amount,
    };
    prefab(path, 0x20C, base(0.0), detail)
}

/// A `fuel` condition on [`SOULS`].
fn holding(low: f32, high: f32, mode: i64) -> Condition {
    let kind = SOULS.into();
    Condition::Fuel {
        kind,
        low,
        high,
        mode,
    }
}

/// Fuel, world type and zone tag conditions gate effects on their holder.
#[test]
fn fuel_world_type_and_zone_tag_conditions_gate_effects_on_their_holder() {
    let path = |name: &str| format!("abilities/test/{name}");
    let start = vec!["startingzone".to_owned()];
    let deny = Condition::WorldType {
        only: Vec::new(),
        never: vec![10, 11, 15],
    };
    let gate = Condition::SetAll(vec![deny, holding(0.0, 5.0, 2)]);
    let names = ["b1", "b2", "b3", "b4"];
    let listed = names.map(path);
    let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
    let branch = |name: &str, then: &str, (low, high, mode)| {
        let branch = applier(&path(name), &[&path(then)]);
        gated_by(branch, vec![holding(low, high, mode)])
    };
    let prefabs = [
        held_applier(&path("branches"), &listed, NEVER, false, ""),
        branch("b1", "plus3", (0.0, 3.0, 2)),
        branch("b2", "plus2", (4.0, 4.0, 2)),
        branch("b3", "plus1", (5.0, 5.0, 2)),
        branch("b4", "m", (6.0, 0.0, 0)),
        souls(&path("plus3"), 3.0),
        souls(&path("plus2"), 2.0),
        souls(&path("plus1"), 1.0),
        bare(&path("m"), NEVER),
        souls(&path("two"), 2.0),
        souls(&path("clear"), -6.0),
        gated_by(bare(&path("abroad"), NEVER), vec![gate]),
        gated_by(
            bare(&path("start"), NEVER),
            vec![Condition::ZoneTag(start.clone())],
        ),
        gated_by(
            bare(&path("elsewhere"), NEVER),
            vec![Condition::SetNone(vec![Condition::ZoneTag(start)])],
        ),
    ];
    let mut rig = Rig::new(prefabs);
    let on = |rig: &mut Rig, holder, name: &str| {
        rig.apply(holder, holder, None, &path(name), Via::Applier, 0)
    };
    let refused = Outcome::Refused(Refusal::Requirements);
    let hub = rig.join(1);
    assert_eq!(on(&mut rig, hub, "abroad").outcome(), Some(&refused));
    rig.adventure();
    let alice = rig.join(2);
    on(&mut rig, alice, "two");
    let fires = on(&mut rig, alice, "branches");
    let pools: Vec<(f32, f32)> = (to(&fires.events, 2).into_iter())
        .filter_map(|event| match event {
            WorldEvent::FuelChanged { old, new, .. } => Some((*old, *new)),
            _ => None,
        })
        .collect();
    assert_eq!(pools, [(2.0, 5.0), (5.0, 6.0)]);
    let ran: Vec<(String, Outcome)> = (outcomes(&fires).into_iter())
        .filter(|(prefab, _)| names.contains(&prefab.as_str()))
        .collect();
    let b = |name: &str, outcome: &Outcome| (name.to_owned(), outcome.clone());
    let (done, b2) = (Outcome::Ran, b("b2", &refused));
    assert_eq!(ran, [b("b1", &done), b2, b("b3", &done), b("b4", &done)]);
    assert!(rig.held(alice).contains(&prefab_key(&path("m"))));
    // At 6 the pool is past the `setall`'s 5; spent to 0, it holds there.
    assert_eq!(on(&mut rig, alice, "abroad").outcome(), Some(&refused));
    on(&mut rig, alice, "clear");
    added(on(&mut rig, alice, "abroad").outcome());
    // The spawn stands in a starting zone, tagged `startingzone`; a biome's zone is not.
    let zoned = |rig: &mut Rig| {
        ["start", "elsewhere"].map(|name| on(rig, alice, name).outcome() != Some(&refused))
    };
    assert_eq!(zoned(&mut rig), [true, false]);
    let ground = rig.view().adventure_ground().unwrap();
    let [x, z] = ground.spawn_column();
    let elsewhere = (1..16).map(|step| [x + step * 64, z]).find(|&[x, z]| {
        let zone = ground.zone_at(x, z);
        zone.is_some_and(|zone| ground.recipe().zones[zone].role == crate::worlds::ZoneRole::Biome)
    });
    let [x, z] = elsewhere.expect("a biome's zone east of the spawn");
    let y = rig.view().player(SessionId(2)).unwrap().position.y;
    let there = Position::new(x as f32 + 0.5, y, z as f32 + 0.5);
    let registry = &mut rig.registry;
    (registry.move_player(SessionId(2), there, Rotation::default(), [0.0; 3])).unwrap();
    assert_eq!(zoned(&mut rig), [false, true]);
}

/// The Sundered Uplands' glide reduction under the install's paths and numbers
/// (`crate::zone_effects`): its zone's periodic, every 1.5 s, applies a 0x5C of the three levels'
/// Glide sets, each for a band of zone levels and a holder without the immunity tag.
fn glide_reduction() -> Vec<Prefab> {
    let gl = |name: &str| format!("effects/giantlands/{name}");
    let immune = "gl_glide_reduction_immunity";
    let reduction = |name: &str, glide: f32, (low, high)| {
        let set = vec![modifier(26, op::SET, glide, "")];
        let level = Condition::ZoneLevel { low, high, mode: 2 };
        let free = Condition::SetNone(vec![Condition::Tags(vec![immune.to_owned()])]);
        let reduction = stats(&gl(name), 5.0, set, false);
        refreshable(gated_by(reduction, vec![level, free]), false)
    };
    let levels = ["low", "med", "high"].map(|level| gl(&format!("glide_reduction_{level}")));
    let removal = EffectDetail::Remove(Remove {
        paths: levels.iter().map(|path| prefab_key(path)).collect(),
        tags: Vec::new(),
    });
    let levels = levels.each_ref().map(String::as_str);
    vec![
        timer(
            &gl("periodic_glide_reduction"),
            &gl("glide_reduction_chooser"),
            1.5,
        ),
        applier(&gl("glide_reduction_chooser"), &levels),
        reduction("glide_reduction_low", 15.0, (0, 10)),
        reduction("glide_reduction_med", 10.0, (11, 13)),
        reduction("glide_reduction_high", 5.0, (14, 100)),
        tagged(bare(&gl("glide_reduction_immunity"), NEVER), &[immune]),
        prefab(&gl("remove_glide_reduction"), 0x2F6, base(0.1), removal),
    ]
}

/// The plan's test: in an Uplands world a player wears its zone's periodic from its join, and
/// its glide drops to its zone level's at each 1.5 s period, to 15 at level 10, 10 at 13 and 5
/// at 14, unless it is immune: a ride whose abilities hold the tag ends the reduction at once,
/// and the dismount lets it back at the next period. Out of the Uplands the periodic ends.
#[test]
fn an_uplands_players_glide_drops_at_its_zones_period_unless_immune() {
    use crate::worlds::ZoneLevel;
    let gl = |name: &str| prefab_key(&format!("effects/giantlands/{name}"));
    for (level, glide, name) in [(10, 15.0, "low"), (13, 10.0, "med"), (14, 5.0, "high")] {
        let mut rig = Rig::new(glide_reduction());
        rig.adventure_at(ZoneLevel::new(level).unwrap());
        let alice = rig.join(1);
        let start = rig.registry.stats(SessionId(1)).unwrap().value(26);
        // The periodic, a 0x13C, is the server's alone and untold (`SERVER_ONLY`).
        rig.registry.put_on_zone(SessionId(1), rig.at(0));
        assert!(rig.held(alice).contains(&gl("periodic_glide_reduction")));
        let glide_at = |rig: &mut Rig, ms| {
            rig.tick_timers(ms);
            rig.registry.stats(SessionId(1)).unwrap().value(26)
        };
        assert_eq!(
            glide_at(&mut rig, 1000),
            start,
            "level {level}: before the first period"
        );
        assert_eq!(glide_at(&mut rig, 1500), glide, "level {level}");
        assert!(
            rig.held(alice)
                .contains(&gl(&format!("glide_reduction_{name}")))
        );
        // Refreshed at each period, so it holds past its 5 s.
        assert_eq!(glide_at(&mut rig, 7500), glide);
        // A ride with the immunity: the reduction ends with the mount's removal, and the
        // periods put none back while it rides.
        let ride = vec![gl("glide_reduction_immunity"), gl("remove_glide_reduction")];
        rig.registry
            .ride_abilities(SessionId(1), ride, rig.at(7600));
        assert_eq!(glide_at(&mut rig, 7700), start);
        assert_eq!(glide_at(&mut rig, 12_000), start);
        // The dismount: back at the next period.
        rig.registry
            .ride_abilities(SessionId(1), Vec::new(), rig.at(12_100));
        assert_eq!(glide_at(&mut rig, 13_500), glide);
    }
    // Out of the Uplands, into another biome's zone of the level-10 world, the periodic ends.
    let mut rig = Rig::new(glide_reduction());
    rig.adventure_at(ZoneLevel::new(10).unwrap());
    let alice = rig.join(1);
    rig.registry.put_on_zone(SessionId(1), rig.at(0));
    let ground = rig.view().adventure_ground().unwrap();
    let [x, z] = ground.spawn_column();
    let mut around = (-48..48).flat_map(|i| (-48..48).map(move |j| [x + i * 64, z + j * 64]));
    let away = around.find(|&[x, z]| {
        let zone = ground
            .zone_at(x, z)
            .map(|zone| &ground.recipe().zones[zone]);
        zone.is_some_and(|zone| zone.biome != crate::worlds::Biome::Giantlands)
    });
    let [x, z] = away.expect("a zone beyond the Uplands about the spawn");
    let there = Position::new(x as f32 + 0.5, 80.0, z as f32 + 0.5);
    let moved = rig.registry.move_player_at(
        SessionId(1),
        there,
        Rotation::default(),
        [0.0; 3],
        rig.at(100),
    );
    assert!(moved.is_ok());
    assert!(!rig.held(alice).contains(&gl("periodic_glide_reduction")));
}

/// The Uplands' Jump++ scrolls under the install's paths (FACT, the chain of
/// `item/consumable/giantlands/scroll_mod_jump_*`): an item spawning the kind's removal and its
/// tier's apply list is used by its effects alone; the list goes on in the Uplands alone and
/// under no higher tier, and the periodic it puts on is kept as a boost to its end, a lower tier
/// it replaced forgotten (`crate::boosts`).
#[test]
fn an_uplands_scroll_goes_on_in_the_uplands_alone_and_is_kept_to_its_end() {
    use crate::worlds::ZoneLevel;
    use libretrv_content::tables::ItemDef;
    let gl = |name: &str| format!("effects/giantlands/{name}");
    let tier = |name: &str, seconds: f32, tag: &str, higher: &[&str]| {
        let mut scroll = timer(
            &gl(&format!("scroll_mod_jump_{name}")),
            &gl("buff_mod_jump"),
            1.5,
        );
        if let Some(effect) = &mut scroll.effect {
            effect.base.duration = seconds;
        }
        let scroll = tagged(scroll, &[tag]);
        let higher = (higher.iter())
            .map(|tag| Condition::Tags(vec![(*tag).to_owned()]))
            .collect();
        let gate = Condition::SetAll(vec![
            Condition::ZoneTag(vec!["Giantlands".to_owned()]),
            Condition::SetNone(higher),
        ]);
        let list = gl(&format!("scroll_mod_jump_{name}"));
        let apply = applier(&gl(&format!("apply_scroll_mod_jump_{name}")), &[&list]);
        [scroll, gated_by(apply, vec![gate])]
    };
    let jump = vec![modifier(9, op::ADD, 50.0, "gl_miscbuff")];
    let zoned = Condition::ZoneTag(vec!["Giantlands".to_owned()]);
    let removal = EffectDetail::Remove(Remove {
        paths: ["1hour", "1day"]
            .map(|name| prefab_key(&gl(&format!("scroll_mod_jump_{name}"))))
            .to_vec(),
        tags: Vec::new(),
    });
    let mut prefabs = vec![
        gated_by(stats(&gl("buff_mod_jump"), 5.0, jump, true), vec![zoned]),
        prefab(&gl("remove_misc_mods"), 0x2F6, base(0.0), removal),
    ];
    prefabs.extend(tier("1hour", 3600.0, "gl_misc_bronze", &["gl_misc_silver"]));
    prefabs.extend(tier("1day", 86_400.0, "gl_misc_silver", &[]));
    let item = |name: &str| ItemDef {
        spawns: vec![
            gl("remove_misc_mods"),
            gl(&format!("apply_scroll_mod_jump_{name}")),
        ],
        ..ItemDef::new(&format!("item/consumable/giantlands/zq_{name}"))
    };
    let table = Prefabs::from_prefabs(prefabs.clone());
    let tables = crate::loot_tags::LootTags::builtin();
    assert!(crate::boosts::effect_use(&table, tables, &item("1day")));
    let mut rig = Rig::new(prefabs);
    // A use as the authority's: every spawn's CanApply first, then all of them put on.
    let use_item = |rig: &mut Rig, holder, name: &str, ms| {
        let path = gl(&format!("apply_scroll_mod_jump_{name}"));
        if super::use_refusal(rig.view(), holder, &path, rig.at(ms)).is_some() {
            return false;
        }
        rig.apply(
            holder,
            holder,
            None,
            &gl("remove_misc_mods"),
            Via::Applier,
            ms,
        );
        rig.apply(holder, holder, None, &path, Via::Applier, ms);
        rig.instance().keep_offline(SessionId(1));
        true
    };
    // Outside the Uplands, a novice world, its list is refused.
    rig.adventure();
    let alice = rig.join(1);
    assert!(!use_item(&mut rig, alice, "1hour", 0));
    // In a level-10 world, on the Uplands' arrival: the bronze, then the silver over it.
    let mut rig = Rig::new(table.iter().cloned());
    rig.adventure_at(ZoneLevel::new(10).unwrap());
    let alice = rig.join(1);
    assert!(use_item(&mut rig, alice, "1hour", 0));
    let left = |rig: &Rig, ms| rig.registry.boosts(SessionId(1), rig.at(ms)).unwrap();
    let hour = prefab_key(&gl("scroll_mod_jump_1hour"));
    let day = prefab_key(&gl("scroll_mod_jump_1day"));
    let kept = |path: &String, ms| std::collections::BTreeMap::from([(path.clone(), ms)]);
    assert_eq!(left(&rig, 1000), kept(&hour, 3_599_000));
    assert!(use_item(&mut rig, alice, "1day", 2000));
    assert_eq!(left(&rig, 2000), kept(&day, 86_400_000));
    assert!(!rig.held(alice).contains(&hour));
    // The bronze under the silver is refused, the silver kept.
    assert!(!use_item(&mut rig, alice, "1hour", 3000));
    assert_eq!(left(&rig, 3000), kept(&day, 86_399_000));
}

/// `prefab`, a 0x5C, with its list `delay` seconds on and its s1.f7 `ends_with`.
fn delayed(mut prefab: Prefab, delay: f64, ends_with: &[&str]) -> Prefab {
    if let Some(Component {
        detail: EffectDetail::Apply(apply),
        ..
    }) = &mut prefab.effect
    {
        apply.delay = delay;
        apply.field_7 = ends_with.iter().map(|path| prefab_key(path)).collect();
    }
    prefab
}

/// A 0x5C delays its list for any caster, applies it at each refresh, and ends by its s1.f7.
#[test]
fn a_0x5c_delays_its_list_for_any_caster_applies_it_at_each_refresh_and_ends_by_its_f7() {
    let path = |name: &str| format!("abilities/test/{name}");
    let paths = ["clear", "plus", "late"].map(path);
    let one_shot = delayed(applier(&path("plus"), &[&path("one")]), 0.05, &[]);
    let mut prefabs = vec![
        applier(&path("cast"), &paths.each_ref().map(String::as_str)),
        souls(&path("two"), 2.0),
        souls(&path("clear"), -6.0),
        souls(&path("one"), 1.0),
        one_shot,
        delayed(
            held_applier(&path("late"), &[&path("m")], 1.0, false, ""),
            0.1,
            &[],
        ),
        gated_by(bare(&path("m"), NEVER), vec![holding(1.0, 0.0, 0)]),
        held_applier(&path("h"), &[&path("one")], 1.0, false, ""),
    ];
    let (x, y) = (path("x"), path("y"));
    let p = held_applier(&path("p"), &[&x, &y], NEVER, true, "ui/test_icon.png");
    prefabs.extend([delayed(p, 0.0, &[&x]), bare(&x, NEVER), bare(&y, NEVER)]);
    let remove = |name: &str, what: &str| {
        let paths = vec![prefab_key(&path(what))];
        let detail = EffectDetail::Remove(libretrv_content::tables::Remove {
            paths,
            tags: Vec::new(),
        });
        prefab(&path(name), 0x2F6, base(0.0), detail)
    };
    prefabs.extend([remove("drop_x", "x"), remove("drop_p", "p")]);
    let mut world_ender = delayed(applier(&path("bomb"), &[&path("mark")]), 1.5, &[]);
    if let Some(effect) = &mut world_ender.effect {
        effect.base.duration = 1.0;
    }
    prefabs.extend([world_ender, bare(&path("mark"), NEVER)]);
    let mut rig = Rig::new(prefabs);
    let alice = rig.join(1);
    let on = |rig: &mut Rig, name: &str, ms| {
        rig.apply(alice, alice, None, &path(name), Via::Applier, ms)
    };
    let pools = |events: &[Outgoing]| -> Vec<(f32, f32)> {
        (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::FuelChanged { old, new, .. } => Some((*old, *new)),
                _ => None,
            })
            .collect()
    };
    let m = prefab_key(&path("m"));
    on(&mut rig, "two", 0);
    // The clear goes on at once, the gain at 0.05 s, and the gate after it at 0.1 s.
    assert_eq!(pools(&on(&mut rig, "cast", 0).events), [(2.0, 0.0)]);
    assert!(pools(&rig.tick_timers(40)).is_empty());
    assert_eq!(pools(&rig.tick_timers(80)), [(0.0, 1.0)]);
    assert!(!rig.held(alice).contains(&m));
    rig.tick_timers(120);
    assert!(rig.held(alice).contains(&m));
    // A second fire 0.04 s after the first adds a copy (f6 0) and still gains.
    let first = on(&mut rig, "h", 200);
    let again = on(&mut rig, "h", 240);
    assert_ne!(added(again.outcome()), added(first.outcome()));
    assert_eq!(
        [first, again].map(|fire| pools(&fire.events)),
        [[(1.0, 2.0)], [(2.0, 3.0)]]
    );
    // X's end ends P, which takes Y; P's own end takes X and Y without ending again.
    let removed = |events: &[Outgoing]| -> Vec<EntityId> {
        (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EffectRemoved { effect, .. } => Some(*effect),
                _ => None,
            })
            .collect()
    };
    for (drop, ends) in [("drop_x", [0, 1, 2]), ("drop_p", [1, 0, 2])] {
        let held = on(&mut rig, "p", 300);
        let ids: Vec<EntityId> = (held.steps.iter())
            .filter_map(|step| match step.outcome {
                Outcome::Added(id) => Some(id),
                _ => None,
            })
            .collect();
        let [p, x, y] = ids[..] else {
            panic!("{ids:?}")
        };
        let gone = removed(&on(&mut rig, drop, 320).events);
        assert_eq!(gone, ends.map(|k| [x, p, y][k]));
    }
    // A mob's of base 1 s and s1.f10 1.5 applies its list at its end.
    let mob = rig.mob(1);
    rig.apply(mob, mob, None, &path("bomb"), Via::Applier, 0);
    let mark = prefab_key(&path("mark"));
    rig.tick_timers(960);
    assert!(!rig.held(mob).contains(&mark));
    rig.tick_timers(1_000);
    assert_eq!(rig.held(mob), [mark]);
}

/// A `transient` tag, a drain and a held 0x5C's stats child are not told, but its mods are.
#[test]
fn a_transient_tag_a_drain_and_a_held_0x5cs_stats_child_are_not_told_but_its_mods_are() {
    let path = |name: &str| format!("abilities/test/{name}");
    let (s, d) = (path("s"), path("d"));
    let with_tags = |prefab: Prefab, tag: &str| {
        let mut prefab = tagged(prefab, &[tag]);
        prefab.components.push(0xD4);
        prefab
    };
    let drain = Drain {
        period: 1.0,
        health: 1,
        ..Drain::default()
    };
    let ghostly = vec![modifier(11, op::MULTIPLY, 0.1, "testghost")];
    let mut rig = Rig::new([
        with_tags(held_applier(&path("t"), &[], NEVER, false, ""), TRANSIENT),
        held_applier(&path("p"), &[&s, &d], NEVER, true, "ui/test_icon.png"),
        stats(&s, NEVER, ghostly, false),
        prefab(&d, 0x25E, base(NEVER), EffectDetail::Drain(drain)),
        with_tags(held_applier(&path("r"), &[], NEVER, false, ""), "realtag"),
    ]);
    let alice = rig.join(1);
    rig.join(2);
    let mut told = |name: &str| -> Vec<String> {
        let applied = rig.apply(alice, alice, None, &path(name), Via::Applier, 0);
        (to(&applied.events, 2).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EffectAdded { prefab, .. } => Some(prefab.clone()),
                WorldEvent::EffectStatsChanged { .. } => Some("mods".to_owned()),
                _ => None,
            })
            .collect()
    };
    assert!(told("t").is_empty());
    assert_eq!(told("p"), [prefab_key(&path("p")), "mods".to_owned()]);
    assert_eq!(told("r"), [prefab_key(&path("r"))]);
    assert_eq!(rig.held(alice).len(), 5);
    // A player who comes later is shown the same: P's add and S's mods, not S's or D's add.
    let shown = rig.join_told(3);
    let shown = (to(&shown, 3).into_iter()).filter_map(|event| match event {
        WorldEvent::EffectAdded { holder, prefab, .. } if *holder == alice => Some(prefab.clone()),
        WorldEvent::EffectStatsChanged { player, .. } if *player == alice => Some("mods".into()),
        _ => None,
    });
    let (p, r) = (prefab_key(&path("p")), prefab_key(&path("r")));
    assert_eq!(shown.collect::<Vec<_>>(), [p, "mods".to_owned(), r]);
}

#[test]
fn a_heal_timer_fires_a_period_after_the_tick_it_fired_on_by_the_band_its_holders_rank_meets() {
    const TIMER: &str = "abilities/test/timer";
    const SPLITTER: &str = "abilities/test/splitter";
    const LOW: &str = "abilities/test/heal_low";
    const HIGH: &str = "abilities/test/heal_high";
    const BIG: &str = "abilities/test/big_timer";
    const SWIFT: &str = "abilities/test/swift";
    const RANK: &str = "abilities/test/rank";
    let rank = vec![modifier(25, op::ADD, 100_000.0, "testrank")];
    let mut rig = Rig::new([
        timer(TIMER, SPLITTER, 0.33),
        applier(SPLITTER, &[LOW, HIGH]),
        banded(heal(LOW, 0.2), 0, 9_999, 2),
        banded(heal(HIGH, 0.4), 100_000, 0, 0),
        timer(BIG, SWIFT, 0.1),
        heal(SWIFT, 0.2),
        stats(RANK, NEVER, rank, false),
    ]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.hurt_by_bob(0);
    let hurt = rig.registry.player_health(SessionId(1)).unwrap();
    // Bob's timer heals Alice through the low band's 0x5C; Bob's own, at a rank of 100,000, the
    // high band's, and his big timer heals him itself.
    rig.apply(alice, bob, None, TIMER, Via::Applier, 0);
    rig.apply(bob, bob, None, RANK, Via::Applier, 0);
    rig.apply(bob, bob, None, TIMER, Via::Applier, 0);
    rig.apply(bob, bob, None, BIG, Via::Applier, 0);
    let mut adds = Vec::new();
    let mut healed = Vec::new();
    for ms in (40..=2_520).step_by(40) {
        let events = rig.tick_timers(ms);
        adds.extend(adds_at(ms, &events));
        healed.extend(to(&events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::Healed {
                target,
                healer,
                amount,
                health_after,
            } => Some((ms, *target, *healer, *amount, *health_after)),
            _ => None,
        }));
    }
    // 0.33 s is nine ticks, 0.1 s three: each fire a period after the tick it fired on, the
    // 0x5C's heal in map f1 and the timer's own in f0.
    let (low, high, swift) = (prefab_key(LOW), prefab_key(HIGH), prefab_key(SWIFT));
    let first: Vec<_> = adds.iter().filter(|add| add.0 <= 720).cloned().collect();
    let small = |ms, holder, prefab: &String| (ms, holder, prefab.clone(), EffectMap::F1);
    let big = |ms| (ms, bob, swift.clone(), EffectMap::F0);
    assert_eq!(
        first,
        [
            big(120),
            big(240),
            small(360, alice, &low),
            small(360, bob, &high),
            big(360),
            big(480),
            big(600),
            small(720, alice, &low),
            small(720, bob, &high),
            big(720),
        ]
    );
    // A fifth of Alice's most at each, healed by herself as the timer's s1 casts, until she is
    // whole; then they heal nothing.
    let fifth = f64::from(0.2f32) * hurt.max;
    let (mut health, mut expected) = (hurt.now, Vec::new());
    while health < hurt.max {
        let after = (health + fifth).min(hurt.max);
        expected.push((
            360 * (expected.len() as u64 + 1),
            alice,
            alice,
            after - health,
            after,
        ));
        health = after;
    }
    assert_eq!(healed, expected);
    assert!(adds.iter().any(|add| add.0 == 2_520 && add.1 == alice));
}

/// An at-once timer fires inside its add, even when its list ends at the next tick.
#[test]
fn an_at_once_timer_fires_inside_its_add_even_when_its_list_ends_at_the_next_tick() {
    use libretrv_content::tables::{ENERGY_SET_COMPONENT, SetEnergy, TAUNT_COMPONENT, Taunt};
    let path = |name: &str| format!("abilities/test/g1_{name}");
    let (h, m, e, r) = (path("heal"), path("mark"), path("energy"), path("end"));
    let (l, l2, t, t2, still) = (path("l"), path("l2"), path("t"), path("t2"), path("still"));
    let at_once = |path: &str, always: bool| {
        let mut timer = timer(path, &h, 1.0);
        if let Some(Component { base, detail, .. }) = &mut timer.effect {
            base.duration = 2.5;
            if let EffectDetail::Periodic(periodic) = detail {
                (periodic.at_once, periodic.always) = (true, always);
            }
        }
        timer
    };
    let set = SetEnergy {
        start: 0.0,
        end: 0.0,
        most: -1,
    };
    let remove = EffectDetail::Remove(Remove {
        paths: vec![prefab_key(&l2)],
        tags: Vec::new(),
    });
    let finder = finder_of(16, 25.0, &["Hostile"], "None");
    let taunt = EffectDetail::Taunt(Taunt {
        taunter: Taunt::OWNER,
    });
    let mut rig = Rig::new([
        at_once(&t, true),
        at_once(&t2, true),
        at_once(&still, false),
        heal(&h, 0.1),
        held_applier(&l, &[&t, &m], NEVER, true, ""),
        bare(&m, 5.0),
        held_applier(&l2, &[&t2, &e], NEVER, true, ""),
        prefab(
            &e,
            ENERGY_SET_COMPONENT,
            base(NEVER),
            EffectDetail::SetEnergy(set),
        ),
        trigger(&path("trigger"), &r, |low| low.energy_at_most = Some(0.0)),
        prefab(&r, 0x2F6, base(0.0), remove),
        Prefab {
            finder: Some(Box::new(finder)),
            ..prefab(&path("taunt"), TAUNT_COMPONENT, base(3.0), taunt)
        },
    ]);
    let alice = rig.join(1);
    rig.join(2);
    rig.hurt_by_bob(10);
    let heals = |events: &[Outgoing], on: EntityId| {
        let heal = prefab_key(&h);
        let adds = adds_at(0, events).into_iter();
        adds.filter(|add| add.1 == on && add.2 == heal).count()
    };
    let before = rig.registry.player_health(SessionId(1)).unwrap();
    let applied = rig.apply(alice, alice, None, &l, Via::Applier, 20);
    let after = rig.registry.player_health(SessionId(1)).unwrap();
    assert!((after.now - before.now - f64::from(0.1f32) * before.max).abs() < 1e-6);
    let order: Vec<String> = adds_at(20, &applied.events)
        .into_iter()
        .map(|add| add.2)
        .collect();
    let (heal, mark) = (prefab_key(&h), prefab_key(&m));
    let first = |path: &String| order.iter().position(|added| added == path);
    assert!(
        first(&heal) < first(&mark) && first(&heal).is_some(),
        "{order:?}"
    );
    // Then at about 1 and 2 s, and no more by its end at 2.52 s.
    let mut healed = heals(&applied.events, alice);
    for ms in (40..=3_000).step_by(40) {
        healed += heals(&rig.tick_timers(ms), alice);
    }
    assert_eq!(healed, 3);
    // The trigger hears the list's energy set and ends it, and its timer, at the next tick.
    rig.apply(alice, alice, None, &path("trigger"), Via::Applier, 3_100);
    let mut healed = heals(
        &rig.apply(alice, alice, None, &l2, Via::Applier, 3_120)
            .events,
        alice,
    );
    assert_eq!(healed, 1);
    for ms in (3_160..=5_000).step_by(40) {
        healed += heals(&rig.registry.tick(rig.at(ms)), alice);
        assert!(!rig.held(alice).contains(&prefab_key(&t2)));
    }
    assert_eq!(healed, 1);
    // A still mob's timer without s2.f1 heals it neither at its add nor later.
    let mob = rig.mob(1);
    let mut healed = heals(
        &rig.apply(mob, mob, None, &still, Via::Applier, 5_100)
            .events,
        mob,
    );
    for ms in (5_120..=6_000).step_by(40) {
        healed += heals(&rig.tick_timers(ms), mob);
    }
    assert_eq!(healed, 0);
    // The taunt's finder has found the mob when its add returns.
    let applied = rig.apply(alice, alice, None, &path("taunt"), Via::Hit, 6_020);
    let turned = rig.effects().get(added(applied.outcome())).unwrap();
    assert_eq!(turned.state.turned, Some(vec![mob]));
}

#[test]
fn a_held_0x5c_with_an_icon_is_told_and_its_end_takes_its_children_with_it() {
    const GROWTH: &str = "abilities/test/growth";
    const SWAP: &str = "abilities/test/swap";
    let mut rig = Rig::new([
        held_applier(GROWTH, &[SWAP], 20.0, true, "ui/test_icon.png"),
        bare(SWAP, 24.0),
    ]);
    let alice = rig.join(1);
    let applied = rig.apply(alice, alice, None, GROWTH, Via::Applier, 0);
    let growth = added(applied.outcome());
    assert_eq!(
        adds_at(0, &applied.events),
        [
            (0, alice, prefab_key(GROWTH), EffectMap::F1),
            (0, alice, prefab_key(SWAP), EffectMap::F1)
        ]
    );
    assert!(rig.tick_effects(20_000).is_empty());
    // At its 20 s end its 24 s child goes with it.
    let gone: Vec<EntityId> = to(&rig.tick_effects(20_040), 1)
        .into_iter()
        .map(|event| match event {
            WorldEvent::EffectRemoved { effect, .. } => *effect,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(gone.len(), 2);
    assert_eq!(gone[0], growth);
    assert!(rig.held(alice).is_empty());
}

#[test]
fn a_held_0x5c_without_an_icon_is_silent_its_tag_counts_and_each_0x220_sets_its_holders_removal() {
    const FULL: &str = "abilities/test/full";
    const LIFE: &str = "abilities/test/life";
    const LATER: &str = "abilities/test/later";
    const WARY: &str = "abilities/test/wary";
    let removal = |path: &str, seconds| Prefab {
        path: prefab_key(path),
        components: vec![0x220],
        sets_removal: Some(seconds),
        ..Prefab::default()
    };
    let mut rig = Rig::new([
        tagged(held_applier(FULL, &[LIFE], NEVER, false, ""), &["testfull"]),
        removal(LIFE, 2.0),
        removal(LATER, 0.5),
        immune(bare(WARY, 1.0), &["testfull"]),
    ]);
    let alice = rig.join(1);
    let plant = rig.instance().ids().next();
    rig.hold_told(plant, alice, Some(10.0), vec![SessionId(1)]);
    let full = rig.apply(plant, alice, None, FULL, Via::Applier, 0);
    added(full.outcome());
    assert_eq!(full.steps[1].outcome, Outcome::Timed);
    assert!(full.events.is_empty());
    assert_eq!(
        rig.apply(plant, alice, None, WARY, Via::Hit, 100).outcome(),
        Some(&Outcome::Refused(Refusal::Immune("testfull".into())))
    );
    // A second 0x220 sets the time anew in place of the first one's, as the first did in place
    // of the 0x142's 10 s.
    rig.apply(plant, alice, None, LATER, Via::Applier, 1_000);
    let gone = |events: &[Outgoing]| {
        to(events, 1).iter().any(|event| {
            matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == plant)
        })
    };
    for ms in [1_040, 1_480] {
        assert!(!gone(&rig.registry.tick(rig.at(ms))));
    }
    assert!(gone(&rig.registry.tick(rig.at(1_520))));
    assert!(rig.held(plant).is_empty());
}

// triggers

/// A server-only kind is told when its prefab also holds what the players see, a particle effect
/// here, and not otherwise.
#[test]
fn a_server_only_effect_is_told_by_its_prefabs_shape() {
    const SILENT: &str = "abilities/test/silent";
    const SHOWN: &str = "abilities/test/shown";
    let mut shown = trigger(SHOWN, SILENT, |_| {});
    shown.components.push(0x2C);
    let mut rig = Rig::new([trigger(SILENT, SHOWN, |_| {}), shown]);
    let alice = rig.join(1);
    let silent = rig.apply(alice, alice, None, SILENT, Via::Applier, 0);
    assert!(adds_at(0, &silent.events).is_empty());
    let told = rig.apply(alice, alice, None, SHOWN, Via::Applier, 0);
    assert_eq!(adds_at(0, &told.events).len(), 1, "{told:?}");
}

#[test]
fn a_death_save_fires_its_holders_triggers_at_the_next_tick() {
    const ON_SAVE: &str = "abilities/test/save_trigger";
    const MARK: &str = "abilities/test/save_mark";
    let mut rig = Rig::new([
        trigger(ON_SAVE, MARK, |saved| saved.on_saved = true),
        bare(MARK, 0.2),
    ]);
    let alice = rig.join(1);
    rig.join(2);
    rig.apply(alice, alice, None, ON_SAVE, Via::Applier, 0);
    pvp(&mut rig.registry, &mut rig.store, rig.world);
    let lethal = flat_hit(1_000_000);
    let now = rig.at(10);
    rig.registry
        .strike(SessionId(2), Strike::Ability, Some(&lethal), now, &|_| true)
        .unwrap();
    let next = rig.at(40);
    let events = rig.registry.tick(next);
    assert!(
        adds_at(40, &events)
            .iter()
            .any(|add| add.2 == prefab_key(MARK))
    );
}

#[test]
fn a_trigger_fires_at_the_tick_after_its_event_once_per_crossing_and_not_within_its_cooldown() {
    const FULL: &str = "abilities/test/full_trigger";
    const ON_HIT: &str = "abilities/test/hit_trigger";
    const ON_SHOT: &str = "abilities/test/shot_trigger";
    const MEND: &str = "abilities/test/mend";
    const BLOOM: &str = "abilities/test/bloom";
    const MARK: &str = "abilities/test/hit_mark";
    const SHOT: &str = "abilities/test/shot_mark";
    const SPEED: &str = "abilities/test/speed";
    let speed = vec![modifier(18, op::ADD, 100.0, "testspeed")];
    let mut rig = Rig::new([
        trigger(FULL, BLOOM, |full| {
            full.on_healed = true;
            full.health_share = 1.0;
        }),
        trigger(ON_HIT, MARK, |dealt| {
            dealt.on_dealt = true;
            dealt.cooldown = 2.5;
        }),
        trigger(ON_SHOT, SHOT, |shot| {
            shot.on_dealt = true;
            shot.dealt_tag = "testshot".into();
        }),
        heal(MEND, 0.25),
        bare(BLOOM, NEVER),
        bare(MARK, 0.2),
        bare(SHOT, 0.2),
        stats(SPEED, NEVER, speed, false),
    ]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    // Her cooldowns run at CooldownSpeed 100, one second a second.
    for path in [SPEED, FULL, ON_HIT, ON_SHOT] {
        rig.apply(alice, alice, None, path, Via::Applier, 0);
    }
    // Bob's 300 take Alice below her most by more than a quarter and less than a half.
    rig.hurt_by_bob(10);
    let (mut adds, mut cooled) = (Vec::new(), Vec::new());
    for ms in (20..=4_200).step_by(20) {
        let now = rig.at(ms);
        let events = match ms {
            _ if ms % 40 == 0 => rig.registry.tick(now),
            500 => {
                rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1e9), 1);
                Vec::new()
            }
            60 | 100 | 140 => rig.apply(alice, bob, None, MEND, Via::Applier, ms).events,
            1_020 | 2_020 | 4_020 => {
                let strike = rig
                    .registry
                    .strike(SessionId(1), Strike::Ability, None, now, &|_| true);
                strike.unwrap().events
            }
            _ => Vec::new(),
        };
        let marks = [prefab_key(BLOOM), prefab_key(MARK), prefab_key(SHOT)];
        adds.extend(
            adds_at(ms, &events)
                .into_iter()
                .filter(|add| marks.contains(&add.2)),
        );
        cooled.extend(to(&events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::CooldownStarted { player, started } if *player == alice => {
                Some((ms, started.path.clone(), started.cooldown.duration))
            }
            _ => None,
        }));
    }
    // The second heal fills her: the bloom at the next tick, not again at the third. Her hits
    // put the mark on at the next tick and start its cooldown, which keeps the one at 2.02 s off;
    // a strike carries no shot's tag.
    let add = |ms, path: &str| (ms, alice, prefab_key(path), EffectMap::F0);
    assert_eq!(adds, [add(120, BLOOM), add(1_040, MARK), add(4_040, MARK)]);
    let cooldown = |ms| (ms, prefab_key(MARK), 2.5);
    assert_eq!(cooled, [cooldown(1_040), cooldown(4_040)]);
}

/// A fire that refreshes its target's held copy starts no cooldown of the trigger, so the next
/// hit fires again; one that adds a copy starts it (FACT `FUN_1406c16c0` returns 0 for a refresh).
#[test]
fn a_trigger_fire_that_refreshes_a_held_copy_starts_no_cooldown() {
    const ON_HIT: &str = "abilities/test/refresh_trigger";
    const MARK: &str = "abilities/test/refresh_mark";
    let mut mark = bare(MARK, 60.0);
    mark.refreshes.refreshable = true;
    let mut rig = Rig::new([
        trigger(ON_HIT, MARK, |dealt| {
            dealt.on_dealt = true;
            dealt.cooldown = 2.5;
        }),
        mark,
    ]);
    let alice = rig.join(1);
    rig.apply(alice, alice, None, ON_HIT, Via::Applier, 0);
    let mark = rig.apply(alice, alice, None, MARK, Via::Applier, 0);
    let Some(Outcome::Added(mark)) = mark.outcome().cloned() else {
        panic!("{:?}", mark.outcome());
    };
    rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1e9), 1);
    let (mut refreshed, mut cooled) = (Vec::new(), Vec::new());
    for ms in (1_000..=3_200).step_by(20) {
        let now = rig.at(ms);
        let events = match ms {
            _ if ms % 40 == 0 => rig.registry.tick(now),
            1_020 | 2_020 => {
                let strike = rig
                    .registry
                    .strike(SessionId(1), Strike::Ability, None, now, &|_| true);
                strike.unwrap().events
            }
            _ => Vec::new(),
        };
        for event in to(&events, 1) {
            match event {
                WorldEvent::EffectRefreshed { effect, .. } if *effect == mark => {
                    refreshed.push(ms);
                }
                WorldEvent::CooldownStarted { player, started } if *player == alice => {
                    cooled.push((ms, started.path.clone()));
                }
                _ => {}
            }
        }
    }
    // Each hit refreshes her mark at the next tick; neither starts the trigger's 2.5 s.
    assert_eq!(refreshed, [1_040, 2_040]);
    assert!(cooled.is_empty(), "{cooled:?}");
}

/// Base f9 starts at every apply that lands, and a silent one ends silent.
#[test]
fn base_f9_starts_at_every_apply_that_lands_and_a_silent_one_ends_silent() {
    use libretrv_content::tables::{MeleeShape, Pulse};
    let path = |name: &str| format!("abilities/test/sh1_{name}");
    let names = [
        "speed",
        "k",
        "i",
        "d",
        "x",
        "y",
        "fuel",
        "z",
        "pulse",
        "cooled_mob",
    ];
    let [speed, k, i, d, x, y, fuel, z, pulse, cooled] = names.map(path);
    let cools = |mut prefab: Prefab, seconds: f32| {
        prefab.apply_cooldown = seconds;
        prefab
    };
    let fires = Pulse {
        applies: by_holder(&z),
        period: 100.0,
        shape: Some(MeleeShape::Sphere { radius: 20.0 }),
        bone: String::new(),
        offset: [0.0; 3],
        at_holder: false,
        keeps_holder: false,
        delay: 0.0,
    };
    let mob_prefab = Prefab {
        path: prefab_key(&cooled),
        components: vec![0x112],
        ..Prefab::default()
    };
    // Her cooldowns run at CooldownSpeed 100, one second a second.
    let one_a_second = vec![modifier(18, op::ADD, 100.0, "testspeed")];
    let mut rig = Rig::new([
        stats(&speed, NEVER, one_a_second, false),
        held_applier(&k, &[&i], 10.0, true, ""),
        intercept(&i, NEVER, 0, true, false, &[(&x, &d)]),
        bare(&d, 0.1),
        cools(tagged(spawner(&x), &["silentcooldown"]), 0.75),
        cools(tagged(applier(&y, &[&fuel]), &["silentcooldown"]), 2.0),
        souls(&fuel, 1.0),
        cools(refreshable(stats(&z, 10.0, Vec::new(), false), false), 1.0),
        prefab(&pulse, 0x108, base(10.0), EffectDetail::Pulse(fires)),
        mob_prefab.clone(),
    ]);
    let alice = rig.join(1);
    let mut seed = MobSeed::new("testmob", Data::builtin(), 1e9);
    (seed.search, seed.ai.p_start) = (0.0, 0.0);
    seed.prefab = Some(Arc::new(mob_prefab));
    let (mob, other) = (rig.mobs(1, seed.clone(), 1)[0], rig.mobs(1, seed, 1)[0]);
    let outcome = |applied: &Application, name: &str| {
        let key = prefab_key(name);
        let step = applied.steps.iter().find(|step| step.prefab == key);
        step.map(|step| step.outcome.clone())
    };
    let (mut blasts, mut souls_gained, mut z_outcomes) = (Vec::new(), Vec::new(), Vec::new());
    let (mut silent_starts, mut mob_cooled, mut held) = (Vec::new(), Vec::new(), Vec::new());
    for ms in (0..=2_400).step_by(40) {
        let mut events = rig.registry.tick(rig.at(ms));
        let mut on = |rig: &mut Rig, holder, name: &str| {
            let applied = rig.apply(holder, alice, None, name, Via::Applier, ms);
            events.extend(applied.events.clone());
            applied
        };
        match ms {
            0 => {
                on(&mut rig, alice, &speed);
                on(&mut rig, mob, &k);
                on(&mut rig, other, &z);
            }
            1_200 => {
                let fired = on(&mut rig, alice, &pulse).steps.into_iter();
                let fired = fired.filter(|step| step.prefab == prefab_key(&z));
                held.extend(fired.map(|step| step.outcome));
            }
            _ => {}
        }
        if [0, 320, 800].contains(&ms) {
            let struck = rig.apply(mob, alice, None, &d, Via::Hit, ms);
            assert!(matches!(struck.outcome(), Some(Outcome::Added(_))), "{ms}");
            let asked = struck
                .spawns
                .iter()
                .filter(|spawn| spawn.prefab == prefab_key(&x));
            blasts.extend(asked.map(|_| ms));
        }
        if [0, 1_000, 2_120].contains(&ms) {
            let paid = on(&mut rig, alice, &y).events;
            let gained = to(&paid, 1).into_iter();
            let gained = gained.filter(|e| matches!(e, WorldEvent::FuelChanged { .. }));
            souls_gained.push(gained.count());
        }
        if [0, 520, 1_120, 1_600].contains(&ms) {
            z_outcomes.push(outcome(&on(&mut rig, alice, &z), &z));
        }
        for event in to(&events, 1) {
            match event {
                WorldEvent::CooldownStarted { player, started } if *player == alice => {
                    let silent = started.cooldown.sound.is_empty();
                    silent_starts.push((ms, started.path.clone(), silent));
                }
                WorldEvent::MobCooled {
                    mob: cooled,
                    path,
                    effect: true,
                    silent,
                } if [mob, other].contains(cooled) => {
                    mob_cooled.push((ms, *cooled, path.clone(), *silent));
                }
                _ => {}
            }
        }
    }
    assert_eq!(blasts, [0, 800]);
    let (x, z) = (prefab_key(&x), prefab_key(&z));
    mob_cooled.retain(|end| (end.1, &end.2) == (mob, &x) || (end.1, &end.2) == (other, &z));
    let ends = [
        (760, mob, x.clone(), true),
        (1_000, other, z.clone(), false),
        (1_560, mob, x, true),
    ];
    assert_eq!(mob_cooled, ends);
    assert_eq!(souls_gained, [1, 0, 1]);
    let y = prefab_key(&y);
    silent_starts.retain(|start| start.1 == y);
    assert_eq!(silent_starts, [(0, y.clone(), true), (2_120, y, true)]);
    let refused = Some(Outcome::Refused(Refusal::Cooldown));
    assert!(matches!(z_outcomes[0], Some(Outcome::Added(_))));
    assert!(matches!(z_outcomes[2], Some(Outcome::Refreshed(_))));
    assert_eq!([&z_outcomes[1], &z_outcomes[3]], [&refused, &refused]);
    assert!(held.contains(&Outcome::Refused(Refusal::Held)), "{held:?}");
}

/// A pulse due on a mob killed earlier in the same tick fires nothing; a live mob's fires.
#[test]
fn a_pulse_due_on_a_mob_killed_earlier_in_the_tick_fires_nothing() {
    use libretrv_content::tables::{MeleeShape, Pulse};
    const PULSE: &str = "abilities/test/pulse";
    let fires = Pulse {
        applies: by_holder(MARK),
        period: 100.0,
        shape: Some(MeleeShape::Sphere { radius: 20.0 }),
        bone: String::new(),
        offset: [0.0; 3],
        at_holder: false,
        keeps_holder: false,
        delay: 0.5,
    };
    let mut rig = Rig::new([
        bare(MARK, NEVER),
        prefab(PULSE, 0x108, base(NEVER), EffectDetail::Pulse(fires)),
    ]);
    let alice = rig.join(1);
    let doomed = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1.0), 1)[0];
    let lives = rig.mob(1);
    for mob in [doomed, lives] {
        rig.apply(mob, mob, None, PULSE, Via::Applier, 0);
    }
    // The tick at 0.5 s, when both are due: its ends, a strike that kills one, then its timers.
    rig.tick_effects(500);
    let now = rig.at(500);
    let struck = rig
        .registry
        .strike(SessionId(1), Strike::Ability, None, now, &|_| true)
        .unwrap();
    assert!(to(&struck.events, 1).iter().any(|event| matches!(
        event,
        WorldEvent::MobHit { mob, died: true, .. } if *mob == doomed
    )));
    rig.instance().sim.tick_periodic(now);
    let marked_by: Vec<EntityId> = rig
        .effects()
        .on(alice)
        .filter(|effect| effect.prefab == prefab_key(MARK))
        .map(|effect| effect.caster)
        .collect();
    assert_eq!(marked_by, [lives]);
}

/// The holders' index answers [`EffectStore::on`] as a walk of every effect did: the same effects
/// in the same order, through adds, ends and an id held again by another holder.
#[test]
fn the_holders_index_answers_as_a_walk_of_every_effect() {
    let start = Instant::now();
    let effect = |id: u64, holder: u64| Effect {
        id: EntityId(id),
        prefab: String::new(),
        component: 0,
        holder: EntityId(holder),
        caster: EntityId(holder),
        source: None,
        map: EffectMap::F1,
        transient: false,
        tags: Vec::new(),
        parent: None,
        told: true,
        rpc_refresh: false,
        start,
        end: None,
        removal: None,
        refreshes: 0,
        state: KindState::default(),
    };
    let mut store = EffectStore::new();
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut draw = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    for _ in 0..20_000 {
        let id = 100 + draw(300);
        if draw(3) == 0 {
            store.remove(EntityId(id));
        } else {
            store.insert(EntityId(id), effect(id, 1 + draw(12)));
        }
        let holder = EntityId(1 + draw(12));
        let indexed: Vec<EntityId> = store.on(holder).map(|held| held.id).collect();
        let walked = store.iter().filter(|held| held.holder == holder);
        assert_eq!(indexed, walked.map(|held| held.id).collect::<Vec<_>>());
    }
}

/// A MaxHealth mod of f5 bit 2 rescales a mob's health keeping its share, one without leaves it
/// where it was within its most, and an 0x102 HealthRegen × 0 holds its heal at home (U13).
#[test]
fn a_rescaling_max_health_mod_keeps_a_mobs_share_and_a_regen_x0_holds_its_heal() {
    use crate::mobs::sheet::RESCALES_HEALTH;
    let mut buff = modifier(2, op::MULTIPLY, 3.0, "testbuff");
    buff.flags |= RESCALES_HEALTH;
    let plain = modifier(2, op::MULTIPLY, 3.0, "testplain");
    let hold = modifier(4, op::MULTIPLY, 0.0, "testhold");
    let mut rig = Rig::new([
        stats("abilities/test/buff", 10.0, vec![buff], false),
        stats("abilities/test/plain", 10.0, vec![plain], false),
        stats("abilities/test/hold", 10.0, vec![hold], false),
    ]);
    let alice = rig.join(1);
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 2);
    let healths = |rig: &mut Rig| {
        let vitals = &rig.instance().sim.ents.vitals;
        (mobs.iter())
            .map(|mob| (vitals[mob].now(), vitals[mob].max))
            .collect::<Vec<_>>()
    };
    for &mob in &mobs {
        let vitals = rig.instance().sim.ents.vitals.get_mut(&mob).unwrap();
        *vitals = Vitals::born(500.0, 1000.0).unwrap();
    }
    rig.apply(mobs[0], alice, None, "abilities/test/buff", Via::Hit, 0);
    rig.apply(mobs[1], alice, None, "abilities/test/plain", Via::Hit, 0);
    assert_eq!(healths(&mut rig), [(1500.0, 3000.0), (500.0, 3000.0)]);
    let heal = |rig: &mut Rig, mob: EntityId| rig.instance().sim.ents.brain[&mob].heal_factor();
    assert_eq!(heal(&mut rig, mobs[0]), 1.0);
    rig.apply(mobs[0], alice, None, "abilities/test/hold", Via::Hit, 0);
    assert_eq!(heal(&mut rig, mobs[0]), 0.0);
}

/// The Delve's engine rules (FACT `FUN_1408f27f0`, `FUN_1408f5f70`, `FUN_140705870`; OBSERVED the
/// vampirism mutator): Under Pressure's HealthRegen scales by the depth squared, a Delve player's
/// context is 0x31 and a hub's stays 1, a brain holder's periodic fires only in brain state 2, and
/// a leech with a 2 s cooldown heals once per 2 s.
#[test]
fn delve_depth_scales_its_modifiers_a_brain_fires_in_state_2_and_a_leech_cools_2_s() {
    use crate::stats::{
        DELVE_CONTEXT, DELVE_WORLD_TYPE, HEALTH_REGEN, WORLD_CONTEXT, context, depth_scale,
        in_world, pvp_context, world_bits,
    };
    use libretrv_content::tables::Leech;
    // Under Pressure: HealthRegen Add, f2 −1, f6 4, f7 1, f8 404,500 (FACT, the install).
    let pressure = Modifier {
        depth_factor: 4.0,
        depth_mode: 1,
        added: 404_500.0,
        ..modifier(
            HEALTH_REGEN as i64,
            op::ADD,
            -1.0,
            "delve_healthregen_scaling",
        )
    };
    let mut sheet = StatSheet::new([0.0; crate::stats::STAT_COUNT]);
    sheet.set(Source::Effect(1), vec![pressure]);
    let regen = |sheet: &mut StatSheet, depth| {
        sheet.set_depth(depth);
        sheet.value(HEALTH_REGEN)
    };
    assert_eq!(regen(&mut sheet, None), 404_499.0);
    assert_eq!(regen(&mut sheet, Some(100)), 244_500.0);
    assert_eq!(regen(&mut sheet, Some(160)), -5_100.0);
    // The scale is bound at 1e9, but a creature's MaxHealth at 9.22e18; f7 0 never scales.
    let health = Modifier {
        depth_factor: 1e6,
        depth_mode: 1,
        ..modifier(2, op::ADD, 1.0, "test")
    };
    assert_eq!(depth_scale(&health, Some(1_000), false), 1e9);
    assert_eq!(depth_scale(&health, Some(1_000), true), 1e18);
    let plain = Modifier {
        depth_mode: 0,
        ..health.clone()
    };
    assert_eq!(depth_scale(&plain, Some(1_000), true), 1.0);
    // A Delve player's context: 0x31 with the owned class's bit, 57 (OBSERVED), PvP kept apart.
    assert_eq!(world_bits(DELVE_WORLD_TYPE), DELVE_CONTEXT);
    assert_eq!(world_bits(12), WORLD_CONTEXT);
    assert_eq!(in_world(context(true), DELVE_CONTEXT), 57);
    assert_eq!(
        pvp_context(in_world(context(true), DELVE_CONTEXT), true),
        59
    );

    const LEECH: &str = "abilities/test/dv_vampirism";
    let leech = Leech {
        health: 0.05,
        energy: 0.0,
        once: true,
        cooldown: 2.0,
    };
    let vampirism = Prefab {
        apply_cooldown: 2.0,
        ..prefab(LEECH, 0x232, base(NEVER), EffectDetail::Leech(leech))
    };
    let (heal_path, timer_path) = ("abilities/test/dv_heal", "abilities/test/dv_timer");
    let mut still = timer(timer_path, heal_path, 1.0);
    if let Some(Component {
        detail: EffectDetail::Periodic(periodic),
        ..
    }) = &mut still.effect
    {
        periodic.always = false;
    }
    let mut rig = Rig::new([vampirism, heal(heal_path, 0.1), still]);
    // Alice's cooldowns run at the base rate, 100.
    let mut seed = PlayerSeed::new(account(&mut rig.store, 1));
    seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
    let (store, world) = (&mut rig.store, rig.world);
    rig.registry.join(store, world, SessionId(1), seed).unwrap();
    let alice = rig.registry.player(SessionId(1)).unwrap().entity;
    // A hub player keeps context 1 and takes no depth.
    assert_eq!(rig.registry.world_context(rig.world), WORLD_CONTEXT);
    rig.registry.set_delve_depth(rig.world, 100);
    let sheet = rig.registry.stats(SessionId(1)).unwrap();
    assert_eq!((sheet.context(), sheet.depth()), (context(true), None));

    // The leech fires at the first hit once its cooldown from the add ran, then 2 s on each time;
    // the add's start names the ready sound, the fires' none (OBSERVED, 4 of 4 and 0 of 269).
    let sounds = |events: &[Outgoing]| -> Vec<String> {
        let started = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::CooldownStarted { started, .. } => Some(started.cooldown.sound.clone()),
            _ => None,
        });
        started.collect()
    };
    rig.registry.tick(rig.at(0));
    let added = rig.apply(alice, alice, None, LEECH, Via::Applier, 0);
    assert_eq!(sounds(&added.events), [crate::cooldowns::START_SOUND]);
    let vitals = rig.instance().sim.ents.vitals.get_mut(&alice).unwrap();
    *vitals = Vitals::born(100.0, 1000.0).unwrap();
    let (mut fired, mut restarted) = (Vec::new(), Vec::new());
    for ms in (20..=6_600).step_by(20) {
        rig.registry.tick(rig.at(ms));
        if ms % 300 != 0 {
            continue;
        }
        let now = rig.at(ms);
        let events = rig.instance().sim.leech(alice, 100.0, now, None);
        fired.extend(to(&events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::Healed { target, amount, .. } if *target == alice => Some((ms, *amount)),
            _ => None,
        }));
        restarted.extend(sounds(&events));
    }
    assert_eq!(fired, [(2_100, 5.0), (4_200, 5.0), (6_300, 5.0)]);
    assert_eq!(restarted, ["", "", ""]);

    // A mob's periodic without s2.f1 fires not while it idles, then each period in its chase.
    let mob = rig.mob(1);
    let start = 7_000;
    rig.apply(mob, mob, None, timer_path, Via::Applier, start);
    let heals = |events: &[Outgoing]| {
        let heal = prefab_key(heal_path);
        let adds = adds_at(0, events).into_iter();
        adds.filter(|add| add.1 == mob && add.2 == heal).count()
    };
    let mut idle = 0;
    for ms in (start + 40..=start + 2_500).step_by(40) {
        idle += heals(&rig.tick_timers(ms));
    }
    let mut acts = Vec::new();
    let now = rig.at(start + 2_500);
    let brain = &mut rig.instance().sim.ents.brain.get_mut(&mob).unwrap().ai;
    brain.retarget(now, alice, &mut acts);
    let mut chasing = 0;
    for ms in (start + 2_540..=start + 5_000).step_by(40) {
        chasing += heals(&rig.tick_timers(ms));
    }
    assert_eq!((idle, chasing), (0, 2));
}
