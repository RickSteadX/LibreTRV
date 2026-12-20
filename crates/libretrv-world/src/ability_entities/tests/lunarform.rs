//! Lunarform.

use super::*;

/// What a player is told of Alice in the Lunarform test below: her fuel 7 and her energy, as told
/// last, her effects held, by id, the fuel tiers added and the effects refreshed.
struct ToldOfAlice {
    alice: EntityId,
    fuel: f32,
    energy: Option<i32>,
    held: BTreeMap<EntityId, String>,
    tiers_added: usize,
    refreshed: Vec<String>,
}

impl ToldOfAlice {
    fn of(alice: EntityId) -> Self {
        Self {
            alice,
            fuel: 0.0,
            energy: None,
            held: BTreeMap::new(),
            tiers_added: 0,
            refreshed: Vec::new(),
        }
    }

    fn see(&mut self, events: &[Outgoing]) {
        for event in to(events, 1) {
            match event {
                WorldEvent::FuelChanged {
                    entity,
                    kind: 7,
                    new,
                    ..
                } if *entity == self.alice => self.fuel = *new,
                WorldEvent::EnergySet { energy, .. } => self.energy = Some(*energy),
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    prefab,
                    component,
                    ..
                } if *holder == self.alice => {
                    self.tiers_added += usize::from(*component == 0x1CE);
                    self.held.insert(*effect, prefab.clone());
                }
                WorldEvent::EffectRefreshed { effect, .. } => {
                    self.refreshed.extend(self.held.get(effect).cloned());
                }
                WorldEvent::EffectRemoved { effect, .. } => {
                    self.held.remove(effect);
                }
                _ => {}
            }
        }
    }

    fn holds(&self, path: &str) -> bool {
        self.held.values().any(|held| held == path)
    }
}

/// The install's Lunarform starts at 99, ends by drain, death or switch, and comes back.
#[test]
fn lunarform_ends_three_ways() {
    let Some(real) = installed() else {
        return;
    };
    let lancer = |name: &str| format!("abilities/lunarlancer/revamp/{name}");
    let class = |key| real.classes.by_key(key).expect("held").id;
    let (moon, knight) = (class("lunarlancer"), class("knight"));
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    rig.pvp();
    let mut told = ToldOfAlice::of(alice);
    let (worn, bar) = (
        vec![(1, lancer("madness"))],
        vec![lancer("moon_blessing_delegate")],
    );
    let switch = |rig: &mut Rig, class, ms| {
        let mut told = (rig.registry)
            .switch_class(&mut rig.store, SessionId(1), class)
            .unwrap();
        let (worn, bar) = if class == moon {
            (worn.clone(), bar.clone())
        } else {
            (Vec::new(), Vec::new())
        };
        let now = rig.at(ms);
        told.extend(rig.registry.switch_wear(SessionId(1), worn, bar, now));
        told
    };
    let sets = |events: &[Outgoing]| -> Vec<i32> {
        (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EnergySet { energy, .. } => Some(*energy),
                _ => None,
            })
            .collect()
    };
    let set = |rig: &mut Rig, ms, value| {
        let now = rig.at(ms);
        let player = rig.registry.player_mut(SessionId(1)).unwrap();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(value, stats);
    };
    // The form's told 30 s pieces: its polymorph and its swap.
    let pieces = ["madness_effect_polymorph", "madness_effect_swap_abilities"].map(lancer);
    let formed = |told: &ToldOfAlice| pieces.iter().filter(|piece| told.holds(piece)).count();
    // At 99 a press of the delegate at `ms` playing `tier`, its end 10 ms on.
    let press = |rig: &mut Rig, ms, counter, tier: &str| {
        set(rig, ms, 99);
        let picker = PickedBy {
            item: 2,
            path: lancer("moon_blessing_delegate"),
            fuel: Some(lancer("moon_blessing_delegate")),
        };
        let path = lancer(tier);
        let begin = AbilityInput::Picked {
            item: 3,
            counter,
            path: path.clone(),
            hit: ShotHit::Full,
            picker,
        };
        let mut told = rig.input(1, ms, begin);
        told.extend(rig.input(1, ms + 10, end(counter, &path)));
        told
    };
    let ticks = |rig: &mut Rig, from: u64, to: u64| -> Vec<Outgoing> {
        (from..=to)
            .step_by(40)
            .flat_map(|ms| rig.tick(ms))
            .collect()
    };
    let switched = (rig.registry)
        .switch_class(&mut rig.store, SessionId(1), moon)
        .unwrap();
    told.see(&switched);
    let now = rig.at(10);
    set(&mut rig, 10, 100);
    let on = rig
        .registry
        .wear(SessionId(1), worn.clone(), bar.clone(), now);
    assert_eq!(sets(&on), [0]);
    told.see(&on);
    // The form.
    told.see(&ticks(&mut rig, 40, 200));
    told.see(&press(&mut rig, 240, 1, "transform_basic"));
    assert_eq!(told.fuel, 1.0);
    let formed_at = ticks(&mut rig, 280, 360);
    told.see(&formed_at);
    assert_eq!(formed(&told), 2);
    let form = rig.registry.polymorph(SessionId(1)).expect("a form");
    assert_eq!(form.skeleton, "lunar_lancer.skeleton.gr2");
    assert_eq!(form.costume, "lunar_lancer_transform.skeleton.gr2");
    let resized = WorldEvent::PlayerResized {
        player: alice,
        factor: 1.5,
    };
    assert!(to(&formed_at, 2).contains(&&resized));
    // Its drain, 4 a second.
    told.see(&ticks(&mut rig, 400, 1_240));
    assert!(
        told.energy
            .is_some_and(|energy| (93..=96).contains(&energy))
    );
    let mut ms = 1_280;
    while told.fuel > 0.0 {
        assert!(ms < 25_000);
        told.see(&rig.tick(ms));
        ms += 40;
    }
    assert!((23_000..24_000).contains(&(ms - 280)), "{ms}");
    assert_eq!(formed(&told), 0);
    assert!(told.holds(&lancer("energy_vfx_projector_trigger")));
    // A death in the form, and the respawn.
    told.see(&press(&mut rig, 25_000, 2, "transform_basic"));
    told.see(&ticks(&mut rig, 25_040, 25_120));
    assert_eq!(formed(&told), 2);
    let lethal = flat_hit(1_000_000);
    let window = Data::builtin().tuning().combat.hit_window;
    for at in [rig.at(25_130) - window, rig.at(25_130)] {
        let struck = rig
            .registry
            .strike(SessionId(2), Strike::Ability, Some(&lethal), at, &|_| true);
        told.see(&struck.unwrap().events);
    }
    told.see(&rig.tick(25_160));
    assert_eq!((told.energy, told.fuel), (Some(0), 0.0));
    told.see(&ticks(&mut rig, 25_200, 28_400));
    let now = rig.at(28_410);
    told.see(&rig.registry.respawn(SessionId(1), now).unwrap());
    told.see(&ticks(&mut rig, 28_440, 28_600));
    assert!(told.holds(&lancer("madness_effect_manager")));
    assert_eq!((formed(&told), told.fuel), (0, 0.0));
    // A switch out of the form and back at 0 energy.
    told.see(&press(&mut rig, 29_000, 3, "transform_basic"));
    told.see(&ticks(&mut rig, 29_040, 29_120));
    assert_eq!(formed(&told), 2);
    let out = switch(&mut rig, knight, 29_130);
    assert!(sets(&out).is_empty());
    told.see(&out);
    assert_eq!((formed(&told), told.fuel), (0, 1.0));
    set(&mut rig, 29_200, 0);
    told.see(&switch(&mut rig, moon, 29_200));
    told.see(&rig.tick(29_240));
    assert_eq!(told.fuel, 0.0);
    told.see(&ticks(&mut rig, 29_280, 29_400));
    assert_eq!(formed(&told), 0);
    // At 100 with no form, a switch out.
    set(&mut rig, 29_500, 100);
    let out = switch(&mut rig, knight, 29_500);
    assert!(sets(&out).is_empty());
    told.see(&out);
    told.see(&switch(&mut rig, moon, 29_600));
    told.see(&ticks(&mut rig, 29_640, 29_960));
    // A manager at each wear: the first, the respawn's and the two switches back.
    assert_eq!(told.tiers_added, 4);
    // Stuck at fuel 1 with no form, twice: the moon kept above the drain by hand for 31 s.
    let mut ms = 30_000;
    for (counter, tier) in [
        (4, "transform_basic"),
        (5, "transform_ult"),
        (6, "transform_ult"),
    ] {
        told.see(&press(&mut rig, ms, counter, tier));
        told.see(&ticks(&mut rig, ms + 40, ms + 120));
        assert_eq!(formed(&told), 2, "{tier} at {ms}");
        for second in 0..31 {
            let from = ms + 160 + second * 1_000;
            set(&mut rig, from, 99);
            told.see(&ticks(&mut rig, from, from + 960));
        }
        assert_eq!((formed(&told), told.fuel), (0, 1.0));
        ms += 32_000;
    }
    // Once more stuck, the drain left to end the form; then a press at 99 starts it afresh.
    told.see(&press(&mut rig, ms, 7, "transform_ult"));
    while told.fuel > 0.0 {
        assert!(ms < 160_000);
        ms += 40;
        told.see(&rig.tick(ms));
    }
    told.refreshed.clear();
    told.see(&press(&mut rig, ms + 1_000, 8, "transform_basic"));
    told.see(&ticks(&mut rig, ms + 1_040, ms + 1_120));
    assert_eq!(formed(&told), 2);
    assert_eq!(told.tiers_added, 4);
    assert_eq!(told.refreshed, Vec::<String>::new());
}
