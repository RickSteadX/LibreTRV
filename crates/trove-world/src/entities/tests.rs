//! docs/ecs-plan.md's tests 4 and 5 on made-up prefabs: a despawn leaves nothing behind, and
//! presence decides inside the birth's list.

use std::sync::Arc;
use std::time::Instant;

use trove_content::tables::{
    AtSpawn, DamageInfo, DamageParameters, Explosion, Prefab, Projectile, prefab_key,
};

use super::*;
use crate::ability_entities::{EntitySpawn, InheritedStats};
use crate::data::Data;
use crate::mobs::{MobSeed, MobView};
use crate::stats::STAT_COUNT;

/// The id the tests' births take.
const ID: EntityId = EntityId(7);

/// A hit of nothing.
fn hit() -> DamageParameters {
    DamageParameters {
        hit: DamageInfo::DEFAULT,
        on_hit: String::new(),
        second_effect: String::new(),
    }
}

/// A made-up prefab holding `components`, each with what a birth reads of it.
fn prefab(components: &[u64]) -> Prefab {
    let has = |wire| components.contains(&wire);
    Prefab {
        path: prefab_key("abilities/test/entity"),
        components: components.to_vec(),
        projectile: has(0xAE).then(|| Projectile {
            life: 1.0,
            hit: hit(),
            impact_vfx: String::new(),
            impact_sound: String::new(),
            mask: 1,
            shape: None,
            field_19: -1,
            ..Projectile::default()
        }),
        explosion: has(0xB2).then(|| Explosion {
            hit: hit(),
            shape: None,
            max_targets: 1,
        }),
        at_spawn: has(0x140).then(AtSpawn::default),
        lifetime: has(0x142).then_some(1.0),
        ..Prefab::default()
    }
}

/// An ability birth of `prefab` at [`ID`], inheriting `stats`, told to session 1.
fn ability(ents: &mut Entities, prefab: &Prefab, stats: Option<InheritedStats>) {
    let spawn = EntitySpawn::new(&prefab.path, [1.0, 2.0, 3.0], EntityId(1));
    let birth = Birth::Ability {
        prefab,
        spawn: &spawn,
        stats,
        told: vec![SessionId(1)],
        born: Instant::now(),
    };
    ents.spawn(ID, birth);
}

/// A mob's seed, its prefab tagged, and its birth record at [`ID`].
fn mob() -> (MobSeed, MobView) {
    let prefab = Prefab {
        path: prefab_key("npc/test/mob"),
        tags: vec!["test_tag".into()],
        ..Prefab::default()
    };
    let seed = MobSeed {
        prefab: Some(Arc::new(prefab)),
        ..MobSeed::new("testmob", Data::builtin(), 1.0)
    };
    let view = MobView {
        entity: ID,
        ability: EntityId(8),
        kind: seed.kind.clone(),
        position: [1.0, 2.0, 3.0],
        home: [1, 2, 3],
        yaw: 0.0,
        max_health: seed.max_health,
        slots: Vec::new(),
    };
    (seed, view)
}

/// How many entities each store holds. It names every store, so a new one breaks its build too.
fn sizes(ents: &Entities) -> [usize; 16] {
    let Entities {
        spawned,
        place,
        owner,
        team,
        vitals,
        stats,
        tags,
        holder,
        projectile,
        blast,
        lifetime,
        stopped,
        told,
        body,
        brain,
        session,
    } = ents;
    [
        spawned.len(),
        place.len(),
        owner.len(),
        team.len(),
        vitals.len(),
        stats.len(),
        tags.len(),
        holder.len(),
        projectile.len(),
        blast.len(),
        lifetime.len(),
        stopped.len(),
        told.len(),
        body.len(),
        brain.len(),
        session.len(),
    ]
}

#[test]
fn an_entity_holding_every_store_leaves_nothing_behind_after_despawn() {
    let mut ents = Entities::default();
    let mut every = prefab(&[0xAE, 0x140, 0x142]);
    every.tags = vec!["test_tag".into()];
    let stats = InheritedStats {
        values: Box::new([0.0; STAT_COUNT]),
        listed: Vec::new(),
    };
    ability(&mut ents, &every, Some(stats));
    // No birth gives a blast beside a projectile, where it stopped is what `flights` adds, and
    // the team, vitals, body, brain and session come from a mob's or a player's birth.
    let (seed, view) = mob();
    ents.team.insert(ID, 1);
    ents.vitals.insert(ID, Vitals::full(1.0));
    ents.blast.insert(ID, Blast { spent: true });
    ents.stopped.insert(ID, [4.0, 5.0, 6.0]);
    ents.body.insert(ID, Body::MOB);
    ents.brain
        .insert(ID, Mind::new(view.clone(), &seed, Instant::now()));
    ents.session.insert(ID, SessionId(1));
    assert_eq!(sizes(&ents), [1; 16]);
    let gone = ents.despawn(ID);
    assert_eq!(
        gone,
        Some(Gone {
            at: [4.0, 5.0, 6.0],
            told: vec![SessionId(1)],
            held: true,
        })
    );
    assert_eq!(sizes(&ents), [0; 16]);
    assert_eq!(ents.despawn(ID), None);
    // A mob's birth, its prefab tagged, fills stores, and its removal takes them all, telling of
    // nothing.
    let born = Instant::now();
    ents.spawn(
        ID,
        Birth::Mob {
            seed: &seed,
            view,
            born,
        },
    );
    assert_ne!(sizes(&ents), [0; 16]);
    assert_eq!(ents.despawn(ID), None);
    assert_eq!(sizes(&ents), [0; 16]);
}

#[test]
fn presence_decides_inside_the_ability_birth_what_flies_and_what_blasts() {
    // Test 5's ally half, an ally prefab's AI and health filling neither, waits for E9's ally
    // birth.
    let cases: [(&[u64], bool, bool); 4] = [
        (&[0xAE], true, false),
        (&[0xB2], false, true),
        // As today: what flies does not blast.
        (&[0xAE, 0xB2], true, false),
        (&[], false, false),
    ];
    for (components, flies, blasts) in cases {
        let mut ents = Entities::default();
        ability(&mut ents, &prefab(components), None);
        assert_eq!(
            (
                ents.projectile.contains_key(&ID),
                ents.blast.contains_key(&ID)
            ),
            (flies, blasts),
            "{components:x?}"
        );
    }
}
