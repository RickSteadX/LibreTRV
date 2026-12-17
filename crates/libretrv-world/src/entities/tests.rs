//! The stores on made-up prefabs: a despawn leaves nothing behind, and presence decides inside
//! the birth's list.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    AtSpawn, Behaviour, DamageInfo, DamageParameters, Explosion, Prefab, Projectile, Sequence,
    prefab_key,
};

use super::*;
use crate::ability_entities::{EntitySpawn, InheritedStats};
use crate::allies::Follow;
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
        projectile: (has(0xAE).then(|| Projectile {
            life: 1.0,
            hit: hit(),
            impact_vfx: String::new(),
            impact_sound: String::new(),
            mask: 1,
            shape: None,
            field_19: -1,
            ..Projectile::default()
        }))
        .map(Box::new),
        explosion: (has(0xB2).then(|| Explosion {
            hit: hit(),
            shape: None,
            offset: [0.0; 3],
            max_targets: 1,
            removes: true,
        }))
        .map(Box::new),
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
        sheet: None,
        told: vec![SessionId(1)],
        born: Instant::now(),
        held: None,
    };
    ents.spawn(ID, birth);
}

/// An ally's follow state, standing.
fn follow() -> Follow {
    Follow {
        npc: prefab_key("collections/pet/test_npc"),
        velocity: [0.0; 3],
        since: Instant::now(),
        pace: crate::allies::Pace::Walk,
        form: libretrv_content::tables::FamiliarForm::Follower,
    }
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
        velocity: [0.0; 3],
        max_health: seed.max_health,
        health: seed.max_health,
        mods: Vec::new(),
        slots: Vec::new(),
        speed: seed.ai.speed,
        told: Vec::new(),
        tags: Vec::new(),
        name: None,
        level: None,
        owner: None,
        from: None,
        ai_flags: 0,
        scale: 1.0,
        added: Vec::new(),
        affixes: Vec::new(),
        delve: None,
        team: seed.team,
        stance: seed.stance,
    };
    (seed, view)
}

/// How many entities each store holds. It names every store, so a new one breaks its build too.
fn sizes(ents: &Entities) -> [usize; 33] {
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
        removal,
        fall,
        pulsed,
        stopped,
        told,
        body,
        brain,
        minion,
        parts,
        session,
        prop,
        ally,
        marker,
        sided,
        hide,
        birth,
        landing,
        device,
        critter_care,
        flower_fuse,
        companion_follower,
        reveal_totem,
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
        removal.len(),
        fall.len(),
        pulsed.len(),
        stopped.len(),
        told.len(),
        body.len(),
        brain.len(),
        minion.len(),
        parts.len(),
        session.len(),
        prop.len(),
        ally.len(),
        marker.len(),
        sided.len(),
        hide.len(),
        birth.len(),
        landing.len(),
        device.len(),
        critter_care.len(),
        flower_fuse.len(),
        companion_follower.len(),
        reveal_totem.len(),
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
        whole: true,
    };
    ability(&mut ents, &every, Some(stats));
    // No birth gives a blast or a fall beside a projectile, where it stopped and its last pulse
    // are what `flights` adds, a removal is a 0x220's, and the team, vitals, body, brain, minion,
    // parts, session, prop and follow state come from a mob's, a minion's, a player's, a prop's
    // or an ally's birth, the side mark from a sided fuse's.
    let (seed, view) = mob();
    ents.team.insert(ID, 1);
    ents.vitals.insert(ID, Vitals::full(1.0));
    ents.blast.insert(ID, Blast { spent: true });
    ents.removal.insert(ID, Instant::now());
    let thrown = EntitySpawn::new("abilities/test/thrown", [0.0; 3], ID);
    ents.fall.insert(ID, Fall::new(&every, &thrown));
    ents.pulsed.insert(ID, Instant::now());
    ents.stopped.insert(ID, [4.0, 5.0, 6.0]);
    ents.body.insert(ID, Body::MOB);
    ents.brain
        .insert(ID, Mind::new(view.clone(), &seed, Instant::now()));
    ents.minion
        .insert(ID, Minion::new(Behaviour::DEFAULT, [0; 3], None));
    let part = libretrv_content::tables::PartEntry {
        attach: "bone".into(),
        share: 0.5,
        sound: String::new(),
        piece: None,
    };
    let parted = Prefab {
        parts: vec![part],
        ..Prefab::default()
    };
    ents.parts
        .extend(crate::mobs::parts::Parts::of(&parted).map(|parts| (ID, parts)));
    ents.session.insert(ID, SessionId(1));
    let prop = RunProp {
        prop: crate::dungeon_runs::Prop::Completion,
        run: crate::dungeon_runs::RunKey::Dungeon([0; 3]),
        partner: None,
    };
    ents.prop.insert(ID, prop);
    ents.ally.insert(ID, follow());
    ents.marker.insert(ID, super::Marked::Mob(ID));
    ents.sided.insert(ID, None);
    let hide = SlotHide {
        slot: 0,
        reason: 1,
        hides: true,
    };
    ents.hide.insert(ID, (ID, hide));
    let born = crate::events::WorldEvent::MinionActivated { minion: ID };
    ents.birth.insert(ID, born);
    ents.landing.insert(ID, EntityId(77));
    let device = crate::delves::devices::DeviceKind::Checkpoint;
    let device = crate::delves::devices::DelveDevice::new(device, String::new(), 0);
    ents.device.insert(ID, device);
    ents.critter_care
        .insert(ID, crate::geode::care::CritterCare::default());
    ents.flower_fuse
        .insert(ID, crate::geode::flowers::FlowerFuse::default());
    let follower = crate::geode::companion::Follower::default();
    ents.companion_follower.insert(ID, follower);
    ents.reveal_totem
        .insert(ID, crate::geode::reveal::Totem::default());
    assert_eq!(sizes(&ents), [1; 33]);
    let gone = ents.despawn(ID);
    assert_eq!(
        gone,
        Some(Gone {
            at: [4.0, 5.0, 6.0],
            told: vec![SessionId(1)],
            held: true,
            hide: Some((ID, hide)),
            landing: Some(EntityId(77)),
        })
    );
    assert_eq!(sizes(&ents), [0; 33]);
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
    assert_ne!(sizes(&ents), [0; 33]);
    assert_eq!(ents.despawn(ID), None);
    assert_eq!(sizes(&ents), [0; 33]);
}

#[test]
fn presence_decides_inside_the_birth_what_flies_what_blasts_and_what_an_ally_takes() {
    let cases: [(&[u64], bool, bool); 4] = [
        (&[0xAE], true, false),
        (&[0xB2], false, true),
        // What flies does not blast.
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
    // An ally's prefab holds a brain, health, stats and effects; its birth takes its team alone.
    let npc = Prefab {
        path: prefab_key("collections/pet/test_npc"),
        components: vec![0x02, 0x0C, 0x0E, 0x56, 0x140],
        health: Some(95.0),
        stats: Some(vec![0.0, 0.0, 95.0]),
        team: Some(3),
        at_spawn: Some(AtSpawn::default()),
        sequences: vec![Sequence {
            abilities: vec!["abilities/test/entity".into()],
            weight: 1,
            condition: None,
        }],
        ..Prefab::default()
    };
    let mut ents = Entities::default();
    let at = [1.0, 2.0, 3.0];
    let follow = follow();
    ents.spawn(
        ID,
        Birth::Ally {
            prefab: Some(&npc),
            at,
            follow,
        },
    );
    // Its place, team, follow state, its `playerally` tag and its effects (Ally Up's size):
    // neither cast, hit nor thinking.
    let ally = [
        0, 1, 0, 1, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0,
    ];
    assert_eq!(sizes(&ents), ally);
    assert_eq!((ents.place[&ID].at, ents.team[&ID]), (at, 3));
}
