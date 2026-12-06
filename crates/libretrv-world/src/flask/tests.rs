//! The flask's rules (module docs) on a made-up vial built as the install's are: a self-cast at
//! slot type 7 that consumes (f10) beside its charges (0x174 of fuel 3 and MaxFlasks) and its worn
//! list, a heal its use puts on, and for the Death-Defying Vial's chain a worn trigger on the death
//! save whose 0x234 drinks it and a 0x322 of 5 s on slot type 7; the minion emblems' floating eye
//! and decoy as the install's are built. Every number is made up but the file's slot types;
//! health is checked as a share of the most.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    AbilityUse, AbilityUses, Applies, Behaviour, EffectDetail, FORCED_USE_COMPONENT, FuelDef,
    FuelDefs, FuelMode, HealingParameters, ITEM_CHARGES_COMPONENT, ITEM_EFFECTS_USE, ItemCharges,
    ItemEffects, PLAYER_EVENT_COMPONENT, PlayerEvent, Prefab, Prefabs, RANDOM_LISTENER_COMPONENT,
    REFLECT_COMPONENT, RandomEffect, Reflect, SELF_CAST_USE, SelfCast, ShotEvent, ShotTimes,
    SlotCooldown, StatEffect, USE_SLOT_COMPONENT, USE_TRIGGER_COMPONENT, UseKind, UseTrigger,
    prefab_key,
};
use libretrv_store::{Store, WorldId};

use crate::combat::HitForm;
use crate::data::Data;
use crate::effects::Via;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Health, Hit, Rolls, Vitals};
use crate::mobs::MobSeed;
use crate::stats::{COOLDOWN_SPEED, HEALTH_REGEN, MAX_HEALTH};
use crate::test_rig::{
    account, adds, base, begin, class, end, flat_hub, hits, hurts, modifier, palette, prefab,
    registry, stats, to, trigger,
};
use crate::{BlockCatalog, ClassCatalog, PlayerSeed, Registry, WorldContent};

const VIAL: &str = "collections/flask/test_vial";
const DRINK: &str = "abilities/test/flask_heal";
const AUTO_USE: &str = "abilities/test/flask_auto_use";
const AUTO_USE_EFFECT: &str = "abilities/test/flask_auto_use_effect";
const EQUIP_COOLDOWN: &str = "abilities/test/equip_flask_cooldown_5";
const VIAL_ITEM: u64 = 9_101;
const FLASK_FUEL: u32 = 3;
const MAX_FLASKS: usize = 16;
const FLASK_SLOT: i64 = 7;
const OWNER: SessionId = SessionId(1);

/// The vial: Q drinks [`DRINK`] for one charge, its use cooldown 0 as every file's, wearing `worn`.
fn vial(worn: &[&str]) -> AbilityUse {
    AbilityUse {
        path: prefab_key(VIAL),
        components: vec![SELF_CAST_USE, ITEM_CHARGES_COMPONENT, ITEM_EFFECTS_USE],
        slot_type: Some(FLASK_SLOT),
        kind: UseKind::SelfCast(SelfCast {
            state: "drink".into(),
            effects: vec![prefab_key(DRINK)],
            cooldown: 0.0,
            cooldown_vfx: String::new(),
            cooldown_sound: String::new(),
            cost: 0,
            field_8: false,
            deferred: false,
            consumes: true,
            field_11: false,
            weapon_check: false,
            field_16: false,
            toggle: false,
            toggle_wait: 0.0,
            field_19: f64::MIN,
            field_20: true,
            charges: 1,
        }),
        charges: Some(ItemCharges {
            capacity: 1,
            capacity_stat: MAX_FLASKS as i64,
            removed_at_empty: false,
            full: "vial.blueprint".into(),
            empty: "vial_empty.blueprint".into(),
            fuel: i64::from(FLASK_FUEL),
        }),
        worn_list: Some(ItemEffects {
            effects: worn.iter().map(|path| prefab_key(path)).collect(),
            casts: false,
        }),
        ..AbilityUse::default()
    }
}

/// The heal of `share` of the most health, forgetting the last death save with `resets_save`.
fn drink(share: f32, resets_save: bool) -> Prefab {
    let heal = HealingParameters {
        health_share: share,
        ..HealingParameters::default()
    };
    prefab(
        DRINK,
        0x1D6,
        base(f32::MIN),
        EffectDetail::Heal { heal, resets_save },
    )
}

/// The Death-Defying Vial's worn chain: its trigger on the death save, its 0x234 on slot type 7
/// and the 5 s 0x322 every vial wears (the file's base f3 0 refuses the 0x234 in a PvP world; the
/// rig's world is none).
fn auto_use() -> Vec<Prefab> {
    let slot = EffectDetail::UseSlot {
        slot_type: FLASK_SLOT,
    };
    let five = EffectDetail::SlotCooldown(SlotCooldown {
        seconds: 5.0,
        slots: vec![FLASK_SLOT],
    });
    vec![
        trigger(AUTO_USE, AUTO_USE_EFFECT, |heard| heard.on_saved = true),
        prefab(AUTO_USE_EFFECT, USE_SLOT_COMPONENT, base(1.0), slot),
        prefab(EQUIP_COOLDOWN, 0x322, base(f32::MIN), five),
    ]
}

/// A hub with one player of MaxFlasks 3, no health regeneration, cooldowns at the base rate and a
/// flask pool of 3, its clock at a tick at 0.
struct Rig {
    registry: Registry,
    hub: WorldId,
    t0: Instant,
    player: EntityId,
}

impl Rig {
    /// The rig of `uses` and `prefabs`, `rows` its `flask.use_cooldowns` ([`super::use_cooldowns`]).
    fn new(uses: Vec<AbilityUse>, prefabs: Vec<Prefab>, rows: &[(&str, f64)]) -> Self {
        Self::with(uses, prefabs, rows, |content| content)
    }

    /// [`Rig::new`] of no rows, its content changed by `change`.
    fn with(
        uses: Vec<AbilityUse>,
        prefabs: Vec<Prefab>,
        rows: &[(&str, f64)],
        change: impl FnOnce(WorldContent) -> WorldContent,
    ) -> Self {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let prefabs = Prefabs::from_prefabs(prefabs);
        let mut abilities = AbilityUses::from_uses(uses).with_readiness(&prefabs);
        assert!(abilities.drinkable(VIAL));
        let rows: BTreeMap<String, f64> = rows.iter().map(|(k, v)| ((*k).into(), *v)).collect();
        super::use_cooldowns(&mut abilities, &rows).unwrap();
        let pool = FuelDef {
            max: 100_000.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: vec![2],
        };
        let content = WorldContent::new(
            blocks,
            ClassCatalog::from_classes(&[class("knight")]).unwrap(),
        )
        .with_abilities(abilities)
        .with_prefabs(prefabs)
        .with_fuels(FuelDefs::from_defs([(FLASK_FUEL, pool)]));
        let content = Arc::new(change(content));
        let mut registry = registry(Arc::clone(&content), flat_hub(&content.blocks));
        let hub = registry.ensure_hub(&mut store).unwrap();
        let mut seed = PlayerSeed::new(account(&mut store, 1));
        seed.base_stats[MAX_FLASKS] = 3.0;
        seed.base_stats[MAX_HEALTH] = 1000.0;
        seed.base_stats[HEALTH_REGEN] = 0.0;
        seed.base_stats[COOLDOWN_SPEED] = 100.0;
        registry.join_hub(&mut store, OWNER, seed).unwrap();
        let player = registry.player(OWNER).unwrap().entity;
        let mut rig = Self {
            registry,
            hub,
            t0: Instant::now(),
            player,
        };
        rig.registry.tick(rig.t0);
        let instance = rig.registry.instance_mut(hub).unwrap();
        instance.sim.change_fuel(player, FLASK_FUEL, 3.0, rig.t0);
        rig
    }

    fn at(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    /// The vial on the bar at slot type 7, worn, at `ms`: what that tells.
    fn wear(&mut self, ms: u64) -> Vec<Outgoing> {
        let worn = vec![(VIAL_ITEM, prefab_key(VIAL))];
        let now = self.at(ms);
        (self.registry).wear(OWNER, worn, vec![prefab_key(VIAL)], now)
    }

    /// Q at `ms`, its begin and its end: what they tell.
    fn q(&mut self, ms: u64, counter: i64) -> Vec<Outgoing> {
        let now = self.at(ms);
        let mut told = (self.registry).ability_input(OWNER, begin(VIAL_ITEM, counter, VIAL), now);
        told.extend((self.registry).ability_input(OWNER, end(counter, VIAL), now));
        told
    }

    fn tick(&mut self, ms: u64) -> Vec<Outgoing> {
        let now = self.at(ms);
        self.registry.tick(now)
    }

    /// A lethal blow at `ms`, then the next tick, whose triggers fire: what both tell.
    fn lethal(&mut self, ms: u64) -> Vec<Outgoing> {
        let (player, now) = (self.player, self.at(ms));
        let instance = self.registry.instance_mut(self.hub).unwrap();
        let mut told = instance.sim.spiked(player, 2.0, now);
        told.extend(self.tick(ms + 40));
        told
    }

    /// The player's health as a share of its most.
    fn health(&self) -> f64 {
        let health = self.registry.player_health(OWNER).unwrap();
        health.now / health.max
    }

    /// The player's health set to `share` of its most.
    fn set_health(&mut self, share: f64) {
        let max = self.registry.player_health(OWNER).unwrap().max;
        let instance = self.registry.instance_mut(self.hub).unwrap();
        let health = Health {
            now: share * max,
            max,
            regen_at: None,
        };
        *instance.sim.ents.vitals.get_mut(&self.player).unwrap() = Vitals::arriving(&health);
    }

    /// The seconds left of the vial's cooldown.
    fn cooling(&mut self) -> f64 {
        let player = self.registry.player_mut(OWNER).unwrap();
        player.cooldowns().remaining(&prefab_key(VIAL))
    }
}

/// The flask pool's changes the owner is told of, (old, new) in order.
fn spends(told: &[Outgoing]) -> Vec<(f32, f32)> {
    let changes = to(told, 1).into_iter().filter_map(|event| match event {
        WorldEvent::FuelChanged {
            kind: FLASK_FUEL,
            old,
            new,
            ..
        } => Some((*old, *new)),
        _ => None,
    });
    changes.collect()
}

/// Whether `told` holds a save, a re-arm or a cancel for the owner.
fn saved(told: &[Outgoing]) -> bool {
    let saved =
        |event: &&WorldEvent| matches!(event, WorldEvent::PlayerHurt { saved: Some(_), .. });
    to(told, 1).iter().any(saved)
}

fn rearmed(told: &[Outgoing]) -> bool {
    let rearm = |event: &&WorldEvent| matches!(event, WorldEvent::SaveRearmed { .. });
    to(told, 1).iter().any(rearm)
}

fn cancelled(told: &[Outgoing]) -> bool {
    let cancel = |event: &&WorldEvent| matches!(event, WorldEvent::InteractionCancelled { .. });
    to(told, 1).iter().any(cancel)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn a_drink_spends_one_charge_heals_and_is_refused_at_none() {
    let mut rig = Rig::new(vec![vial(&[])], vec![drink(0.3, false)], &[]);
    rig.set_health(0.4);
    // Q: one charge of three, and 30 % back.
    assert_eq!(spends(&rig.q(100, 1)), [(3.0, 2.0)]);
    assert!(close(rig.health(), 0.7), "{}", rig.health());
    // Two more, a tick apart, to none.
    assert_eq!(spends(&rig.q(140, 2)), [(2.0, 1.0)]);
    assert_eq!(spends(&rig.q(180, 3)), [(1.0, 0.0)]);
    assert!(close(rig.health(), 1.0));
    // At none Q drinks nothing and is cancelled past its deadline, the pool told as it is, so that
    // the client's predicted spend goes back.
    rig.set_health(0.4);
    assert!(spends(&rig.q(220, 4)).is_empty());
    let after = rig.tick(480);
    assert!(cancelled(&after));
    assert_eq!(spends(&after), [(0.0, 0.0)]);
    assert!(close(rig.health(), 0.4));
}

#[test]
fn the_death_defying_vial_drinks_at_a_save_then_waits_its_data_cooldown() {
    let worn = [AUTO_USE, EQUIP_COOLDOWN];
    let prefabs = || [vec![drink(0.5, true)], auto_use()].concat();
    // The files' 0: the 5 s equip entry, of the vial's path, stops no automatic drink.
    let mut rig = Rig::new(vec![vial(&worn)], prefabs(), &[]);
    rig.wear(0);
    assert!(close(rig.cooling(), 5.0));
    let told = rig.lethal(1_000);
    assert!(saved(&told) && rearmed(&told));
    assert_eq!(spends(&told), [(3.0, 2.0)]);
    assert!(close(rig.health(), 0.5), "{}", rig.health());
    // A trial of 60 s, as data: the drink starts it, and Q shows it.
    let mut rig = Rig::new(vec![vial(&worn)], prefabs(), &[(VIAL, 60.0)]);
    rig.wear(0);
    rig.tick(5_200);
    assert!(close(rig.cooling(), 0.0));
    let told = rig.lethal(6_000);
    assert!(saved(&told) && rearmed(&told));
    assert_eq!(spends(&told), [(3.0, 2.0)]);
    assert!(close(rig.health(), 0.5));
    let started = |event: &&WorldEvent| matches!(event, WorldEvent::CooldownStarted { .. });
    assert!(to(&told, 1).iter().any(started));
    assert!((59.0..=60.0).contains(&rig.cooling()), "{}", rig.cooling());
    // 5 s on a lethal blow is saved, from half health, and nothing is drunk; nor by Q.
    let told = rig.lethal(11_000);
    assert!(saved(&told) && spends(&told).is_empty());
    assert!(spends(&rig.q(11_100, 1)).is_empty());
    assert!(cancelled(&rig.tick(11_400)));
    // Once the 60 s are up the next save drinks again.
    rig.tick(66_100);
    assert!(close(rig.cooling(), 0.0));
    let told = rig.lethal(67_000);
    assert!(saved(&told) && rearmed(&told));
    assert_eq!(spends(&told), [(2.0, 1.0)]);
}

const CRIT_EMBLEM: &str = "collections/flask/test_effect_crit";
const REFUND_EMBLEM: &str = "collections/flask/test_effect_noconsume";
const CRIT: &str = "abilities/test/use_flask_criticalhit";
const CRIT_BUFF: &str = "abilities/test/use_flask_criticalhit_effect";
const REFUND: &str = "abilities/test/use_flask_restorecharge";
const REFUND_EFFECT: &str = "abilities/test/flask_restorecharge_effect";
const THIRD: &str = "abilities/test/use_flask_lasermancy";
const THIRD_BUFF: &str = "abilities/test/use_flask_lasermancy_effect";
const RANDOM: &str = "abilities/test/use_flask_randomeffect_unique_effect";

/// An emblem at `path` of slot type `slot` that wears `listener`, as the install's 0x12A alone.
fn emblem(path: &str, slot: i64, listener: &str) -> AbilityUse {
    AbilityUse {
        path: prefab_key(path),
        components: vec![ITEM_EFFECTS_USE],
        slot_type: Some(slot),
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(listener)],
            casts: false,
        }),
        ..AbilityUse::default()
    }
}

/// A consume listener at `path` on the flask's slot type, its chance 1 and its own `cooldown`,
/// applying `effect` to its holder, which ends with it.
fn listener(path: &str, effect: &str, cooldown: f64) -> Prefab {
    let heard = UseTrigger {
        applies: Applies {
            effect: prefab_key(effect),
            by_holder: true,
            transient: false,
            removed_at_end: true,
        },
        cooldown,
        chance: 1.0,
        on_consume: true,
        item_type: FLASK_SLOT,
    };
    let detail = EffectDetail::UseTrigger(heard);
    prefab(path, USE_TRIGGER_COMPONENT, base(f32::MIN), detail)
}

/// A refreshable 10 s stat buff at `path`.
fn buff(path: &str) -> Prefab {
    let mut buff = stats(path, 10.0, vec![modifier(7, 0, 200.0, "flaskmods")], false);
    buff.refreshes.refreshable = true;
    buff
}

#[test]
fn an_emblem_fires_on_a_drink_by_its_chance_and_its_cooldown() {
    let unique = RandomEffect {
        entries: [CRIT, "abilities/test/use_flask_beserk", THIRD]
            .map(|path| (prefab_key(path), 1.0))
            .to_vec(),
        as_hit: true,
        field_2: true,
        unique: true,
    };
    let refund = EffectDetail::Fuel {
        kind: FLASK_FUEL,
        amount: 1.0,
    };
    let prefabs = vec![
        drink(0.3, false),
        listener(CRIT, CRIT_BUFF, 1.0),
        buff(CRIT_BUFF),
        listener(REFUND, REFUND_EFFECT, 0.1),
        prefab(REFUND_EFFECT, 0x20C, base(0.0), refund),
        listener(THIRD, THIRD_BUFF, 1.0),
        buff(THIRD_BUFF),
        prefab(
            RANDOM,
            RANDOM_LISTENER_COMPONENT,
            base(f32::MIN),
            EffectDetail::RandomListener(unique),
        ),
        auto_use().remove(1),
    ];
    let uses = vec![
        vial(&[]),
        emblem(CRIT_EMBLEM, 30, CRIT),
        emblem(REFUND_EMBLEM, 31, REFUND),
    ];
    let mut rig = Rig::new(uses, prefabs, &[]);
    let worn = [
        (VIAL_ITEM, VIAL),
        (9_102, CRIT_EMBLEM),
        (9_103, REFUND_EMBLEM),
    ];
    let bar = worn.iter().map(|(_, path)| prefab_key(path)).collect();
    let worn = worn
        .iter()
        .map(|&(id, path)| (id, prefab_key(path)))
        .collect();
    let told = rig.registry.wear(OWNER, worn, bar, rig.at(0));
    let added = |told: &[Outgoing], path: &str| -> Option<EntityId> {
        to(told, 1).iter().find_map(|event| match event {
            WorldEvent::EffectAdded { prefab, effect, .. } if *prefab == prefab_key(path) => {
                Some(*effect)
            }
            _ => None,
        })
    };
    let refreshed = |told: &[Outgoing], id: EntityId| {
        let again = |event: &&WorldEvent| matches!(event, WorldEvent::EffectRefreshed { effect, .. } if *effect == id);
        to(told, 1).iter().any(again)
    };
    let cooled = |told: &[Outgoing]| -> Vec<String> {
        let started = to(told, 1).into_iter().filter_map(|event| match event {
            WorldEvent::CooldownStarted { started, .. } => Some(started.path.clone()),
            _ => None,
        });
        started.collect()
    };
    // The listeners are worn but never told.
    assert!(added(&told, CRIT).is_none() && added(&told, REFUND).is_none());
    // A drink: the charge, the Bountiful form's refund and the buff, each listener's cooldown under
    // its own path, all before the drink's own heal.
    let told = rig.q(100, 1);
    assert_eq!(spends(&told), [(3.0, 2.0), (2.0, 3.0)]);
    let crit = added(&told, CRIT_BUFF).expect("the buff");
    assert!(added(&told, CRIT).is_none() && added(&told, REFUND).is_none());
    assert_eq!(cooled(&told), [prefab_key(CRIT), prefab_key(REFUND)]);
    let position = |path: &str| {
        let events = to(&told, 1);
        events.iter().position(|event| {
            matches!(event, WorldEvent::EffectAdded { prefab, .. } if *prefab == prefab_key(path))
        })
    };
    assert!(position(CRIT_BUFF) < position(DRINK));
    // 0.5 s on the 1 s listener waits; the 0.1 s one refunds again.
    rig.tick(560);
    let told = rig.q(600, 2);
    assert_eq!(spends(&told), [(3.0, 2.0), (2.0, 3.0)]);
    assert!(!refreshed(&told, crit) && added(&told, CRIT_BUFF).is_none());
    // At 1.5 s it refreshes the buff.
    rig.tick(1_560);
    assert!(refreshed(&rig.q(1_600, 3), crit));
    // An automatic drink, a 0x234, fires them too.
    rig.tick(2_660);
    let (player, now) = (rig.player, rig.at(2_700));
    let instance = rig.registry.instance_mut(rig.hub).unwrap();
    let applied = instance
        .sim
        .apply((player, player, None), AUTO_USE_EFFECT, Via::Hit, now);
    assert_eq!(spends(&applied.events), [(3.0, 2.0), (2.0, 3.0)]);
    assert!(refreshed(&applied.events, crit));
    // A unique random listener effect leaves out the worn emblem's listener; its missing entry
    // gives nothing when drawn, its third the third's effect.
    let mut drawn = Vec::new();
    for draw in 0..12 {
        let now = now + Duration::from_millis(300 + draw);
        let applied = instance
            .sim
            .apply((player, player, None), RANDOM, Via::Hit, now);
        let picked = applied.steps.iter().filter(|step| step.depth == 1);
        drawn.extend(picked.map(|step| step.prefab.clone()));
    }
    assert!(!drawn.is_empty() && drawn.len() < 12, "{drawn:?}");
    assert!(
        drawn.iter().all(|path| *path == prefab_key(THIRD_BUFF)),
        "{drawn:?}"
    );
}

/// A club's flask fixture's consume listener (the install's `abilities/fixture/flask_effect_N`,
/// chance 1 here), worn under [`crate::abilities::FIXTURE_WORN`] beside the vial
/// (`crate::club_fixtures::effects_of`), gives a charge back on a drink; taken off, none.
#[test]
fn a_club_flask_fixtures_listener_gives_a_charge_back_on_a_drink() {
    const FIXTURE: &str = "abilities/test/fixture_flask_effect";
    let refund = EffectDetail::Fuel {
        kind: FLASK_FUEL,
        amount: 1.0,
    };
    let prefabs = vec![
        drink(0.3, false),
        listener(FIXTURE, REFUND_EFFECT, 0.1),
        prefab(REFUND_EFFECT, 0x20C, base(0.0), refund),
    ];
    let mut rig = Rig::new(vec![vial(&[])], prefabs, &[]);
    let worn = |fixture: bool| {
        let vial = (VIAL_ITEM, prefab_key(VIAL));
        let effect = (crate::abilities::FIXTURE_WORN, prefab_key(FIXTURE));
        let mut worn = vec![vial];
        worn.extend(fixture.then_some(effect));
        worn
    };
    let bar = || vec![prefab_key(VIAL)];
    rig.registry.wear(OWNER, worn(true), bar(), rig.at(0));
    assert_eq!(spends(&rig.q(100, 1)), [(3.0, 2.0), (2.0, 3.0)]);
    rig.registry.wear(OWNER, worn(false), bar(), rig.at(150));
    rig.tick(560);
    assert_eq!(spends(&rig.q(600, 2)), [(3.0, 2.0)]);
}

const REFLECT_EMBLEM: &str = "collections/flask/test_effect_damagereflect";
const BERSERK_EMBLEM: &str = "collections/flask/test_effect_berserk";
const REFLECT: &str = "abilities/test/use_flask_reflect";
const REFLECT_EFFECT: &str = "abilities/test/use_flask_reflect_effect";
const BERSERK: &str = "abilities/test/use_flask_berserk";
const FRENZY: &str = "abilities/test/use_flask_berserk_effect";
const QUEST: &str = "abilities/test/questcomplete_flask_restorecharge";

#[test]
fn a_drink_reflects_hits_and_frenzies_and_a_clear_gives_a_charge_back() {
    let reflect = EffectDetail::Reflect(Reflect {
        share: 0.5,
        holder_fx: String::new(),
        attacker_fx: String::new(),
        spared_tags: Vec::new(),
    });
    let frenzy = EffectDetail::ForcedUse {
        stats: StatEffect {
            modifiers: vec![modifier(7, 0, 50.0, "flaskmods")],
            holder_is_source: false,
        },
        slot_type: 17,
    };
    let quest = EffectDetail::PlayerEvent(PlayerEvent {
        applies: crate::test_rig::by_holder(REFUND_EFFECT),
        on_magic_find: false,
        on_dungeon_done: true,
        cooldown: 30.0,
        chance: 1.0,
    });
    let refund = EffectDetail::Fuel {
        kind: FLASK_FUEL,
        amount: 1.0,
    };
    let prefabs = vec![
        drink(0.3, false),
        listener(REFLECT, REFLECT_EFFECT, 0.0),
        prefab(REFLECT_EFFECT, REFLECT_COMPONENT, base(5.0), reflect),
        listener(BERSERK, FRENZY, 0.0),
        prefab(FRENZY, FORCED_USE_COMPONENT, base(5.0), frenzy),
        prefab(QUEST, PLAYER_EVENT_COMPONENT, base(f32::MIN), quest),
        prefab(REFUND_EFFECT, 0x20C, base(0.0), refund),
    ];
    let uses = vec![
        vial(&[QUEST]),
        emblem(REFLECT_EMBLEM, 30, REFLECT),
        emblem(BERSERK_EMBLEM, 31, BERSERK),
    ];
    let mut rig = Rig::new(uses, prefabs, &[]);
    let worn = [
        (VIAL_ITEM, VIAL),
        (9_102, REFLECT_EMBLEM),
        (9_103, BERSERK_EMBLEM),
    ];
    let bar = worn.iter().map(|(_, path)| prefab_key(path)).collect();
    let worn = worn.iter().map(|&(id, path)| (id, prefab_key(path)));
    rig.registry.wear(OWNER, worn.collect(), bar, rig.at(0));
    let seed = MobSeed::new("testmob", Data::builtin(), 1000.0);
    let mob = crate::test_rig::spawn(&mut rig.registry, 1, seed, 1, rig.t0)[0];
    // A drink: the frenzy is told and held with its modifier, the reflect held but never told.
    let told = rig.q(100, 1);
    let added = adds(&to(&told, 1));
    assert!(
        added.contains(&(rig.player, prefab_key(FRENZY).as_str())),
        "{added:?}"
    );
    assert!(
        added
            .iter()
            .all(|(_, path)| *path != prefab_key(REFLECT_EFFECT))
    );
    let (player, now) = (rig.player, rig.at(200));
    let instance = rig.registry.instance_mut(rig.hub).unwrap();
    let held = |instance: &crate::Instance, path: &str| {
        (instance.sim.effects.on(player)).any(|held| held.prefab == prefab_key(path))
    };
    assert!(held(instance, FRENZY) && held(instance, REFLECT_EFFECT));
    // The mob's blow: half of what she took goes back to it, from her, and the mob's own reflect
    // does not send that back.
    let sim = &mut instance.sim;
    let on_mob = sim.apply((mob, mob, None), REFLECT_EFFECT, Via::Hit, now);
    assert!(adds(&to(&on_mob.events, 1)).is_empty());
    assert!((sim.effects.on(mob)).any(|held| held.prefab == prefab_key(REFLECT_EFFECT)));
    let hit = Hit {
        dealer: sim.dealer_of(mob, None, now).unwrap(),
        damage: crate::test_rig::flat_hit(100),
        form: HitForm::Direct,
        tags: &[],
        spike: false,
    };
    let landing = sim.land(player, &hit, now, Rolls::Never).unwrap();
    let told = to(&landing.events, 1);
    let taken = hurts(&told);
    let back = hits(&told);
    assert_eq!(taken.len(), 1, "{told:?}");
    assert_eq!(back, [(mob, (taken[0].1 * 0.5).trunc())]);
    // A clear she is paid for gives a charge back, then waits its own 30 s.
    let heard = sim.hear_dungeon_done(player, now);
    assert_eq!(spends(&heard.events), [(2.0, 3.0)]);
    let cooled = |event: &&WorldEvent| matches!(event, WorldEvent::CooldownStarted { started, .. } if started.path == prefab_key(QUEST));
    assert!(to(&heard.events, 1).iter().any(cooled));
    let again = sim.hear_dungeon_done(player, now + Duration::from_secs(10));
    assert!(spends(&again.events).is_empty());
}

const CRUCIBLE: &str = "abilities/test/magicfind_flask_restorecharge";

/// The Conjurer's Crucible Vial (the install's `vial_magicfindrefill` wears
/// `magicfind_flask_restorecharge`, a 0x2A2 of s2.f0): a piece Magic Find raised gives a charge
/// back, its line before it; a piece no trigger raised gives none.
#[test]
fn the_crucible_vial_restores_a_charge_when_magic_find_triggers() {
    use libretrv_content::tables::{Gear, ItemCatalog, ItemDef};
    let crucible = EffectDetail::PlayerEvent(PlayerEvent {
        applies: crate::test_rig::by_holder(REFUND_EFFECT),
        on_magic_find: true,
        on_dungeon_done: false,
        cooldown: 0.0,
        chance: 1.0,
    });
    let refund = EffectDetail::Fuel {
        kind: FLASK_FUEL,
        amount: 1.0,
    };
    let prefabs = vec![
        drink(0.3, false),
        prefab(CRUCIBLE, PLAYER_EVENT_COMPONENT, base(f32::MIN), crucible),
        prefab(REFUND_EFFECT, 0x20C, base(0.0), refund),
    ];
    let hat = ItemDef {
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new("equipment/zq_hat")
    };
    let items = ItemCatalog::from_items(vec![hat]);
    let mut rig = Rig::with(vec![vial(&[CRUCIBLE])], prefabs, &[], |content| {
        content.with_items(items)
    });
    rig.wear(0);
    assert_eq!(spends(&rig.q(100, 1)), [(3.0, 2.0)]);
    let piece = || crate::loot::LootDrop {
        owner: OWNER,
        at: crate::geom::Position::new(0.5, 20.0, 0.5),
        items: vec![crate::loot::ItemStack::new("equipment/zq_hat", 1)],
    };
    let (hub, now) = (rig.hub, rig.at(300));
    let plain = rig
        .registry
        .drop_found_loot(hub, piece(), &[], now)
        .unwrap();
    assert!(spends(&plain.events).is_empty());
    let found = rig
        .registry
        .drop_found_loot(hub, piece(), &[0], now)
        .unwrap();
    assert_eq!(spends(&found.events), [(2.0, 3.0)]);
    let told = to(&found.events, 1);
    let line = WorldEvent::MagicFindTriggered { player: rig.player };
    let spawned = |event: &&WorldEvent| matches!(event, WorldEvent::LootSpawned(_));
    let at_line = told.iter().position(|event| **event == line).unwrap();
    assert!(told.iter().position(spawned).unwrap() > at_line);
}

const EYE_EMBLEM: &str = "collections/flask/test_effect_minionspawn_rangedphysical";
const DECOY_EMBLEM: &str = "collections/flask/test_effect_decoy";
const EYE_LISTENER: &str = "abilities/test/use_flask_minionspawn_floateye_physical";
const EYE_SPAWN: &str = "abilities/test/use_flask_minionspawn_floateye_physical_effect";
const EYE: &str = "abilities/test/use_flask_minionspawn_floateye_physical_minion";
const EYE_SHOOT: &str = "abilities/test/use_flask_minionspawn_floateye_shoot_physical";
const EYE_BULLET: &str = "abilities/test/use_flask_minionspawn_floateye_shoot_physical_bullet";
const DECOY_LISTENER: &str = "abilities/test/use_flask_minionspawn_decoy";
const DECOY_SPAWN: &str = "abilities/test/use_flask_minionspawn_decoy_effect";
const DECOY: &str = "abilities/test/use_flask_minionspawn_decoy_minion";
const MINION_MOD: &str = "abilities/test/use_flask_minionspawn_minion_mod";

/// A player's minion of `brain`, full at its birth, of `life` seconds and MaxHealth `most`.
fn flask_minion(path: &str, brain: Behaviour, life: f64, most: f32) -> Prefab {
    let mut stats = vec![0.0; crate::stats::STAT_COUNT];
    stats[MAX_HEALTH] = most;
    for (stat, value) in [(8, 60.0), (12, 1.0), (24, 1.0), (27, 1.0)] {
        stats[stat] = value;
    }
    Prefab {
        path: prefab_key(path),
        kind: 0x58,
        components: vec![0x02, 0x0E, 0x16, 0x2A, 0x2E, 0x56, 0x142, 0xDE],
        health: Some(-1.0),
        stats: Some(stats),
        bounds: Some([0.5, 1.5, 0.5]),
        behaviour: Some(brain),
        lifetime: Some(life),
        slots: Some(16),
        ..Prefab::default()
    }
}

/// The floating eye as the install's: a `throwerBasic` minion of 10 s that holds within 18 and
/// shoots [`EYE_SHOOT`] every 0.5 s, its shooter slowing it ×0.6, its bullet of 100.
fn floating_eye() -> Vec<Prefab> {
    use libretrv_content::tables::{
        DamageInfo, DamageParameters, MeleeShape, Projectile, Sequence, Shooter,
    };
    let thrower = Behaviour {
        class: Behaviour::THROWER.into(),
        near: 12.0,
        reach: 18.0,
        give_up: 10.0,
        ..Behaviour::DEFAULT
    };
    let eye = Prefab {
        search: Some(35.0),
        action_time: Some(0.5),
        sequences: vec![Sequence {
            abilities: vec![prefab_key(EYE_SHOOT)],
            weight: 1,
            condition: None,
        }],
        tags: vec![crate::ability_entities::NO_AGGRO.into()],
        ..flask_minion(EYE, thrower, 10.0, 100.0)
    };
    let shoot = Prefab {
        path: prefab_key(EYE_SHOOT),
        components: vec![0xBA, 0x11E],
        shooter: Some(Box::new(Shooter {
            speed: 45.0,
            life: 1.0,
            state: "melee".into(),
            bullets: vec![prefab_key(EYE_BULLET)],
            cast_modifiers: vec![modifier(8, 4, 0.6, "")],
            ..Shooter::default()
        })),
        brain_use: Some("Shoot".into()),
        ..Prefab::default()
    };
    let bullet = Prefab {
        path: prefab_key(EYE_BULLET),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(Projectile {
            life: 1.0,
            hit: DamageParameters {
                hit: DamageInfo {
                    damage_type: 0,
                    ..crate::test_rig::flat_hit(100)
                },
                on_hit: String::new(),
                second_effect: String::new(),
            },
            mask: 0x40F,
            shape: Some(MeleeShape::Sphere { radius: 0.5 }),
            ..Projectile::default()
        })),
        gravity: Some(0.0),
        ..Prefab::default()
    };
    vec![eye, shoot, bullet]
}

/// The decoy as the install's: an `immobile` lure of 3 s and MaxHealth 6 that uses nothing.
fn decoy() -> Prefab {
    use libretrv_content::tables::{AtSpawn, InlineEffect, REDIRECT_AGGRO_EFFECT};
    let still = Behaviour {
        class: "immobile".into(),
        ..Behaviour::DEFAULT
    };
    let mut decoy = flask_minion(DECOY, still, 3.0, 6.0);
    decoy.components.push(0x140);
    decoy.at_spawn = Some(AtSpawn {
        inline: vec![InlineEffect {
            class: REDIRECT_AGGRO_EFFECT.into(),
            effects: Vec::new(),
            prefab: None,
        }],
        effects: Vec::new(),
    });
    decoy
}

#[test]
fn a_drink_spawns_a_ranged_minion_that_shoots_and_a_decoy() {
    // Each spawn hands its minion the file's +2 OutgoingDamageMod (f14).
    let spawn = |path: &str, minion: &str| {
        let mut spawner = crate::test_rig::spawner(path, minion, &[]);
        if let Some(EffectDetail::Spawn(spawn)) = spawner.effect.as_mut().map(|e| &mut e.detail) {
            spawn.field_14 = vec![prefab_key(MINION_MOD)];
        }
        spawner
    };
    let prefabs = [
        vec![
            drink(0.3, false),
            listener(EYE_LISTENER, EYE_SPAWN, 0.0),
            spawn(EYE_SPAWN, EYE),
            listener(DECOY_LISTENER, DECOY_SPAWN, 0.0),
            spawn(DECOY_SPAWN, DECOY),
            stats(MINION_MOD, -1.0, vec![modifier(12, 1, 2.0, "")], false),
            decoy(),
        ],
        floating_eye(),
    ]
    .concat();
    let uses = vec![
        vial(&[]),
        emblem(EYE_EMBLEM, 30, EYE_LISTENER),
        emblem(DECOY_EMBLEM, 31, DECOY_LISTENER),
    ];
    // Its one shot event 0.1 s into its 0.4 s animation.
    let times = ShotTimes {
        duration: 0.4,
        interruptible: None,
        shots: vec![ShotEvent {
            time: 0.1,
            origin: [0.0, 1.0, 0.0],
        }],
        sides: false,
    };
    let mut rig = Rig::with(uses, prefabs, &[], |mut content| {
        let shot = ((prefab_key(EYE), prefab_key(EYE_SHOOT)), times);
        content.shots = [shot].into_iter().collect();
        content
    });
    let worn = [
        (VIAL_ITEM, VIAL),
        (9_102, EYE_EMBLEM),
        (9_103, DECOY_EMBLEM),
    ];
    let bar = worn.iter().map(|(_, path)| prefab_key(path)).collect();
    let worn = worn.iter().map(|&(id, path)| (id, prefab_key(path)));
    rig.registry.wear(OWNER, worn.collect(), bar, rig.at(0));
    let seed = MobSeed::new("testmob", Data::builtin(), 1e6);
    let mob = crate::test_rig::spawn(&mut rig.registry, 1, seed, 1, rig.t0)[0];
    // A drink spawns both, each of its owner.
    let mut told = rig.q(100, 1);
    let born: BTreeMap<String, EntityId> = to(&told, 1)
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MinionSpawned(view) => Some((view.prefab.clone(), view.entity)),
            _ => None,
        })
        .collect();
    let (eye, decoy) = (born[&prefab_key(EYE)], born[&prefab_key(DECOY)]);
    for ms in (140..=4_000).step_by(40) {
        told.extend(rig.tick(ms));
    }
    let told = to(&told, 1);
    // Within its life the eye's shots hit the mob; the decoy uses and fires nothing.
    let fired = |by: EntityId| {
        let fired = |event: &&&WorldEvent| match event {
            WorldEvent::BulletFired { owner, .. } => *owner == by,
            WorldEvent::MinionUsed { minion, .. } => *minion == by,
            _ => false,
        };
        told.iter().filter(fired).count()
    };
    assert!(fired(eye) >= 2, "{told:?}");
    assert_eq!(fired(decoy), 0);
    let hit = |event: &&WorldEvent| matches!(event, WorldEvent::MobHit { mob: on, attacker, .. } if *on == mob && *attacker == eye);
    assert!(told.iter().any(hit), "{told:?}");
    // The mob goes for the decoy, a lure.
    let lured = |event: &&WorldEvent| matches!(event, WorldEvent::MobHit { mob: on, attacker, .. } if *on == decoy && *attacker == mob);
    assert!(told.iter().any(lured), "{told:?}");
    // The decoy goes at its 3 s, the eye not before its 10.
    let gone = |of: EntityId| {
        told.iter().any(
            |event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == of),
        )
    };
    assert!(gone(decoy) && !gone(eye));
}
