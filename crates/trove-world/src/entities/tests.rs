//! docs/ecs-plan.md's tests 4 and 5 on made-up prefabs: a despawn leaves nothing behind, and
//! presence decides inside the birth's list.

use std::time::Instant;

use trove_content::tables::{
    AtSpawn, DamageInfo, DamageParameters, Explosion, Prefab, Projectile, prefab_key,
};

use super::*;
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
        spawn: &spawn,
        team: 1,
        stats,
        told: vec![SessionId(1)],
        born: Instant::now(),
    };
    ents.spawn(ID, prefab, birth);
}

/// How many entities each store holds. It names every store, so a new one breaks its build too.
fn sizes(ents: &Entities) -> [usize; 12] {
    let Entities {
        spawned,
        place,
        owner,
        team,
        stats,
        tags,
        holder,
        projectile,
        blast,
        lifetime,
        stopped,
        told,
    } = ents;
    [
        spawned.len(),
        place.len(),
        owner.len(),
        team.len(),
        stats.len(),
        tags.len(),
        holder.len(),
        projectile.len(),
        blast.len(),
        lifetime.len(),
        stopped.len(),
        told.len(),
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
    // No birth gives a blast beside a projectile, and where it stopped is what `flights` adds.
    ents.blast.insert(ID, Blast { spent: true });
    ents.stopped.insert(ID, [4.0, 5.0, 6.0]);
    assert_eq!(sizes(&ents), [1; 12]);
    let gone = ents.despawn(ID);
    assert_eq!(
        gone,
        Some(Gone {
            at: [4.0, 5.0, 6.0],
            told: vec![SessionId(1)],
            held: true,
        })
    );
    assert_eq!(sizes(&ents), [0; 12]);
    assert_eq!(ents.despawn(ID), None);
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
