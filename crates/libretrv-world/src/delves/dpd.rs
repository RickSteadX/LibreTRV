//! DelvePlayerData, a player's entry in each tier record's 0x3AC T.f6, and the rating writes
//! (D3c; plan D3c "DPD and rating", gap-2-2 §1.5, §2-§3, gap-2-11 §1.2).
//!
//! - **Its seat** ([`Seed`], [`seat`], trvd's host at the join): op 1 of {f0, f3 Rp, f4 Rb, f5
//!   Minor, f6 Major, f7/f8, f9 = Major + 3, f13 power rank}, f2 never (presence stamps it), f14
//!   when not 0. The pair is the mode's (the private pair, or the class's public one, D0c), the
//!   counts the karma `DelveCompletionMinor`/`Major`; f7/f8 0/1 in a private delve, the two karma
//!   entries' own indices in a public one (u32::MAX for one absent). The first heartbeat after a
//!   seat on tier 0's path writes f4 = W0 + P anew from the record's ratings (`beat`; the
//!   capture's +0.049 s shift of W0 left out).
//! - **The path** (`postpath`, `hooks::on_postpath`, T.f8 set): f3 = Rp + K(S − E) where the
//!   f32 changed, f14 +1. **The boss** (`boss_died`, `hooks::on_boss_death`): f4 likewise with
//!   S of the fight's seconds to now (a late kill's too), f9 +1, f14 +3. The lair's deadline
//!   writes nothing. K is the mode's (25 private, 50 public), a Challenge delve's none. Each
//!   player present is told its pair as a records fact, which its host keeps in its
//!   `DelveRecord` (`RecordsPart::Rated`).
//! - **The next record** ([`carried`], `record::append`): each entry copied without f2, f5 and f6
//!   +1 (the karma the boss death counted).

use std::collections::BTreeMap;
use std::time::Instant;

use serde::Deserialize;

use super::events::{DelveEvent, Part};
use super::rating::{self, Pair, RatingData};
use super::records::{RecordsData, RecordsPart};
use super::service::PlayerData;
use super::store::DelveRecord;
use super::{Delve, DelveData, path};
use crate::DelveKind;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;
use crate::lootbox::Karma;

/// data/delves/run.yaml: a run's players (D3c).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunData {
    /// Where its values come from.
    pub src: String,
    /// A death.
    pub death: super::death::DeathData,
    /// The world's shutdown.
    pub shutdown: super::shutdown::ShutdownData,
    /// DelvePlayerData.
    pub dpd: DpdData,
    /// The experience.
    pub xp: super::xp::XpData,
}

/// run.yaml `dpd` (its comments give each value's source).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DpdData {
    /// f9 at the seat: Major + this.
    pub major_offset: i64,
    /// f7 and f8 in a private delve.
    pub private_slots: [i64; 2],
    /// f14's step at a postpath.
    pub postpath_f14: i64,
    /// f14's step at a boss death.
    pub boss_f14: i64,
}

fn data() -> &'static DpdData {
    &DelveData::builtin().run.dpd
}

/// DelvePlayerData f9 of a player whose `DelveCompletionMajor` count is `major` (Major + 3,
/// OBSERVED 4 of 4 entries); D8's queue row takes it too.
#[must_use]
pub fn f9(major: i64) -> i64 {
    major + data().major_offset
}

/// What a player's seat writes (module docs), which its host reads from its account.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seed {
    /// f3 and f4; `None` (the defaults kept) in a Challenge delve.
    pub pair: Option<Pair>,
    /// f5, the `DelveCompletionMinor` count.
    pub minor: i64,
    /// f6, the `DelveCompletionMajor` count.
    pub major: i64,
    /// f7 and f8.
    pub slots: [i64; 2],
    /// f13.
    pub power_rank: i64,
}

impl Seed {
    /// The seat in a delve of `kind` of a player whose account keeps `record` and `karma`,
    /// rated on class `class` (wire number) at `power_rank`: the counts its karma's, else its
    /// record's completions.
    #[must_use]
    pub fn of(
        kind: DelveKind,
        record: &DelveRecord,
        karma: Option<&Karma>,
        class: i64,
        power_rank: i64,
    ) -> Self {
        let names = &RecordsData::builtin().karma;
        let count = |name: &String, kept: u32| {
            (karma.and_then(|karma| karma.get(name).copied())).unwrap_or(i64::from(kept))
        };
        let slot = |name: &String| {
            let at = karma.and_then(|karma| karma.keys().position(|key| key == name));
            at.map_or(i64::from(u32::MAX), |at| at as i64)
        };
        let slots = match kind {
            DelveKind::Public => [slot(&names.minor), slot(&names.major)],
            DelveKind::Private | DelveKind::Challenge => data().private_slots,
        };
        Self {
            pair: record.pair(kind, class, RatingData::builtin()),
            minor: count(&names.minor, record.completions.minor),
            major: count(&names.major, record.completions.major),
            slots,
            power_rank,
        }
    }
}

/// What the seats keep: whether tier 0's f4 waits on the next heartbeat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DpdState {
    retime: bool,
}

/// The player `player`'s entry in the current tier's record takes `seed` (module docs), once:
/// an entry carried from an earlier tier, or seated before, keeps what it holds. The next flush
/// tells it.
pub fn seat(delve: &mut Delve, player: EntityId, seed: &Seed) {
    let index = delve.service().state().scalars.index;
    let tiers = &mut delve.service_mut().state_mut().tiers;
    let Some(record) = usize::try_from(index).ok().and_then(|i| tiers.get_mut(i)) else {
        return;
    };
    let pd = record.player_mut(player);
    if pd.f5 != PlayerData::default().f5 {
        return;
    }
    if let Some(pair) = seed.pair {
        (pd.f3, pd.f4) = (pair.path, pair.boss);
    }
    (pd.f5, pd.f6) = (seed.minor, seed.major);
    [pd.f7, pd.f8] = seed.slots;
    pd.f9 = f9(seed.major);
    pd.f13 = seed.power_rank;
    delve.dpd.retime = true;
}

/// The heartbeat after a seat: on tier 0's path, f4 = W0 + P of its record's ratings (module
/// docs).
pub(crate) fn beat(instance: &mut Instance) {
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    if !std::mem::take(&mut delve.dpd.retime) {
        return;
    }
    let scalars = &delve.service().state().scalars;
    if scalars.index != 0 || !scalars.path_phase {
        return;
    }
    let target = super::timers::path_target(instance, 0);
    if let Some(delve) = instance.delve.as_mut() {
        let started = delve.started_at();
        delve.service_mut().state_mut().scalars.timer = started + f64::from(target);
    }
}

/// Tier `n`'s path ended, T.f8 its score: each present player's path rating (module docs).
pub(crate) fn postpath(instance: &mut Instance, n: u32) -> Vec<Outgoing> {
    rate(instance, n, rating::Part::Path, None)
}

/// Tier `n`'s boss died at `now`: each present player's boss rating (module docs).
pub(crate) fn boss_died(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    rate(instance, n, rating::Part::Boss, Some(now))
}

/// Tier `n`'s `part` rated for each player present, the boss's to `now`: the writes and the
/// steps of f9 and f14, and each changed pair told to its player.
fn rate(
    instance: &mut Instance,
    n: u32,
    part: rating::Part,
    now: Option<Instant>,
) -> Vec<Outgoing> {
    let Some(depth) = super::plan::plan_of(instance, n).map(|plan| plan.depth) else {
        return Vec::new();
    };
    let present: BTreeMap<i64, (SessionId, EntityId)> = (instance.sim.players.iter())
        .map(|(&session, player)| (player.entity.0.cast_signed(), (session, player.entity)))
        .collect();
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let kind = delve.order().mode;
    let now_ms = now.map(|now| path::unix_ms(delve, now));
    let rating = RatingData::builtin();
    let steps = data();
    let tiers = &mut delve.service_mut().state_mut().tiers;
    let Some(record) = tiers.get_mut(n as usize) else {
        return Vec::new();
    };
    let score = match (part, now_ms) {
        (rating::Part::Boss, Some(now_ms)) => {
            let seconds = (now_ms - record.boss_start_ms) as f64 / 1000.0;
            rating.tier_score(part, seconds)
        }
        _ => record.f8,
    };
    let mut told = Vec::new();
    for pd in &mut record.players {
        let Some(&(session, entity)) = present.get(&pd.player) else {
            continue;
        };
        let mut pair = Pair::new(pd.f3, pd.f4);
        let before = pair.get(part);
        let after = rating.rated(kind, part, before, depth, score);
        let moved = after.filter(|after| after.to_bits() != before.to_bits());
        if let Some(after) = moved {
            pair.set(part, after);
            (pd.f3, pd.f4) = (pair.path, pair.boss);
        }
        match part {
            rating::Part::Path => pd.f14 += steps.postpath_f14,
            rating::Part::Boss => {
                pd.f9 += 1;
                pd.f14 += steps.boss_f14;
            }
        }
        if moved.is_some() {
            told.push((session, entity, pair));
        }
    }
    told.into_iter()
        .map(|(session, player, pair)| {
            let parts = vec![Part::Records(RecordsPart::Rated { kind, pair })];
            let fact = DelveEvent::OwnUpdate { player, parts };
            Outgoing::new(session, WorldEvent::Delve(fact))
        })
        .collect()
}

/// `pd` as the next tier's record copies it (module docs).
#[must_use]
pub fn carried(pd: PlayerData) -> PlayerData {
    let step = |count: i64| if count < 0 { count } else { count + 1 };
    PlayerData {
        entered_ms: 0,
        f5: step(pd.f5),
        f6: step(pd.f6),
        ..pd
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_content::tables::{Prefab, Prefabs};
    use libretrv_store::{Store, WorldId, WorldKind};

    use super::*;
    use crate::delves::ground::templates::{Class, Orient};
    use crate::delves::ground::{BlockIndex, GroundIndex, LairIndex, Marker, StartIndex};
    use crate::delves::plan::{Objective, TierPlan};
    use crate::delves::service::{Fields, PlayerOp, SVal, ServiceChange, ServiceDelta};
    use crate::delves::{DelveOrder, hooks, xp};
    use crate::progress::Progress;
    use crate::test_rig::{account, class, flat_hub, palette, registry};
    use crate::{
        BlockCatalog, ClassCatalog, PlayerSeed, Position, Registry, WorldContent, WorldFactory,
        WorldSpec,
    };

    const ALICE: SessionId = SessionId(1);
    const BOB: SessionId = SessionId(2);
    /// A path mob's prefab, its 0x4E f11 0.2 (FACT the delve creatures').
    const MOB: &str = "npc/zq_path";

    /// A depth-126 private delve's world on flat ground, alice and bob in it at the level cap,
    /// nothing flushed yet.
    fn world() -> (Store, Registry, WorldId) {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let mob = Prefab {
            path: MOB.to_owned(),
            xp_share: Some(0.2),
            ..Prefab::default()
        };
        let content = WorldContent::new(blocks, classes).with_prefabs(Prefabs::from_prefabs([mob]));
        let content = Arc::new(content);
        let flat = flat_hub(&content.blocks);
        let factory = move |spec: &WorldSpec<'_>| {
            flat.setup(&WorldSpec {
                kind: WorldKind::Hub,
                ..*spec
            })
        };
        let mut registry = registry(content, factory);
        let members: Vec<_> = (1..=2).map(|n| account(&mut store, n)).collect();
        let mut order = DelveOrder::private(&DelveData::builtin().world, 126, members.clone());
        order.forced.clear();
        let world = (registry.open_delve(&mut store, &order, 7, (0.0, 1_000))).unwrap();
        for (session, member) in [(ALICE, members[0]), (BOB, members[1])] {
            (registry.join(&mut store, world, session, PlayerSeed::new(member))).unwrap();
            let instance = registry.instance_mut(world).unwrap();
            let player = instance.sim.players.get_mut(&session).unwrap();
            player.position = Position::new(300.0, 32.0, 600.0);
            player
                .progress
                .insert(player.class, Progress::stored(30, 0, 0));
        }
        (store, registry, world)
    }

    /// Tier n's plan by hand at `depth` and zone `level`: no creatures, no mods.
    fn plan(n: u32, depth: u32, level: u32) -> TierPlan {
        TierPlan {
            n,
            depth,
            level,
            vault: false,
            biome: "Graveyard".to_owned(),
            types: Vec::new(),
            rooms: Vec::new(),
            objective: Objective::Checkpoints(12),
            boss: String::new(),
            boss_prefab: "fae_wildfae_queen".to_owned(),
            boss_mods: Vec::new(),
            lair_mod: None,
            path_mod: None,
            mutator: None,
            forced: Vec::new(),
            expired: Vec::new(),
        }
    }

    /// Region 0's ground by hand: its lair alone.
    fn ground() -> GroundIndex {
        let p = [600, 32, 600];
        let block = BlockIndex {
            room: Some(126 * 256 + 12),
            cell: [0; 3],
            family: String::new(),
            class: Class::Other,
            orient: Orient::ALL[0],
            inward: None,
            out: None,
            value: 0,
            bounds: (p.map(|v| v - 32), p.map(|v| v + 31)),
            room_point: p,
            slots: Vec::new(),
            anchors: Vec::new(),
            homes: Vec::new(),
        };
        GroundIndex {
            region: 0,
            depth: 126,
            marker: Marker::default(),
            start: StartIndex {
                block: BlockIndex {
                    room: None,
                    ..block.clone()
                },
                checkpoint: None,
                slots: Vec::new(),
                creature_signs: Vec::new(),
                other_signs: Vec::new(),
            },
            blocks: Vec::new(),
            lair: LairIndex {
                block,
                p,
                floating: None,
                respawn: p,
                deltaliths: Vec::new(),
                trophy: None,
                centre: [0.0; 3],
            },
        }
    }

    /// The fields of `player`'s entry in tier `n` that `deltas` write, op 1 or op 2.
    fn entry(deltas: &[ServiceDelta], n: u64, player: EntityId) -> Option<(bool, Fields)> {
        let changes = deltas.iter().flat_map(|delta| &delta.changes);
        changes.rev().find_map(|change| match change {
            ServiceChange::TiersChanged { tiers, .. } => tiers.iter().find_map(|(i, change)| {
                let found = change.players.iter().find(|(id, _)| *id == player);
                found.filter(|_| *i == n).map(|(_, op)| match op {
                    PlayerOp::Insert(fields) => (true, fields.clone()),
                    PlayerOp::Patch(fields) => (false, fields.clone()),
                })
            }),
            ServiceChange::TiersAppended { from, tiers, .. } => {
                let tier = tiers.get(usize::try_from(n.checked_sub(*from)?).ok()?)?;
                let found = tier.1.iter().find(|(id, _)| *id == player);
                found.map(|(_, fields)| (true, fields.clone()))
            }
            _ => None,
        })
    }

    fn deltas_of(events: &[Outgoing], session: SessionId) -> Vec<ServiceDelta> {
        let deltas = events.iter().filter(|out| out.to == session);
        let deltas = deltas.filter_map(|out| match &out.event {
            WorldEvent::Delve(DelveEvent::Service(delta)) => Some(delta.clone()),
            _ => None,
        });
        deltas.collect()
    }

    fn numbers(fields: &Fields) -> Vec<u64> {
        fields.iter().map(|(num, _)| *num).collect()
    }

    fn value(fields: &Fields, num: u64) -> Option<SVal> {
        let found = fields.iter().find(|(n, _)| *n == num);
        found.map(|(_, value)| value.clone())
    }

    /// The pairs told `session` as records facts.
    fn rated(events: &[Outgoing], session: SessionId) -> Vec<Pair> {
        let parts = events.iter().filter(|out| out.to == session);
        let parts = parts.filter_map(|out| match &out.event {
            WorldEvent::Delve(DelveEvent::OwnUpdate { parts, .. }) => Some(parts),
            _ => None,
        });
        let pairs = parts.flatten().filter_map(|part| match part {
            Part::Records(RecordsPart::Rated { pair, .. }) => Some(*pair),
            _ => None,
        });
        pairs.collect()
    }

    fn gained(events: &[Outgoing], player: EntityId) -> Vec<u32> {
        let grants = events.iter().filter_map(|out| match &out.event {
            WorldEvent::ExperienceGained {
                player: to, amount, ..
            } if *to == player => Some(*amount),
            _ => None,
        });
        let mut grants: Vec<u32> = grants.collect();
        grants.dedup();
        grants
    }

    /// Plan D3c test 2. The seats' op 1 (private 0/1, f9 = Major + 3, no f2, no f14 at 0; a
    /// public seat's class pair and karma indices) and the heartbeat's f4 = W0 + P; run 3's tier
    /// 126 to the bit: the path's f3 5871.9336 → 5880.5615 with f14 +1 and the path end's 3 % of
    /// the Paragon step at zone 13, the late kill's f4 5968.936 → 5955.0957 with f9 +1 and f14 +3,
    /// each pair told; the next record's copy with f5/f6 +1 and no f2; a boss death with S 1
    /// writes no f4 but f9 and f14, and tells nothing; no path end at zone 7; path kills within
    /// the zone's pair, the boss's experience by zone.
    #[test]
    fn seats_ratings_and_experience_write_as_observed() {
        let (_store, mut registry, world) = world();
        let mut now = Instant::now();
        let instance = registry.instance_mut(world).unwrap();
        let alice = instance.sim.players[&ALICE].entity;
        let bob = instance.sim.players[&BOB].entity;

        // The seats, as the host makes them at the join, then the first flush.
        let run3 = Pair::new(5871.9336, 5968.936);
        let seed = Seed {
            pair: Some(run3),
            minor: 290,
            major: 298,
            slots: data().private_slots,
            power_rank: 30924,
        };
        let delve = instance.delve.as_mut().unwrap();
        seat(delve, alice, &seed);
        seat(delve, bob, &seed);
        let service = delve.service_mut();
        service.set_entity(EntityId(41));
        let (op1, fields) = entry(&service.take_deltas(), 0, alice).unwrap();
        assert!(op1);
        assert_eq!(numbers(&fields), [0, 3, 4, 5, 6, 7, 8, 9, 13]);
        let want = [
            (3, SVal::F32(5871.9336)),
            (4, SVal::F32(5968.936)),
            (5, SVal::Int(290)),
            (6, SVal::Int(298)),
            (7, SVal::Int(0)),
            (8, SVal::Int(1)),
            (9, SVal::Int(301)),
            (13, SVal::Int(30924)),
        ];
        for (num, want) in want {
            assert_eq!(value(&fields, num), Some(want), "f{num}");
        }

        // A public seat: the class's pair, the karma entries' own indices.
        let mut record = DelveRecord::default();
        let public = Pair::new(5841.965, 5769.9966);
        record.set_pair(DelveKind::Public, 4, public);
        let mut karma: Karma = (0..66).map(|i| (format!("B{i:02}"), 1)).collect();
        karma.insert("DelveCompletionMinor".to_owned(), 291);
        karma.insert("DelveCompletionMajor".to_owned(), 299);
        let open = Seed::of(DelveKind::Public, &record, Some(&karma), 4, 30924);
        assert_eq!(open.pair, Some(public));
        assert_eq!((open.minor, open.major, open.slots), (291, 299, [67, 66]));
        let private = Seed::of(DelveKind::Private, &record, Some(&karma), 4, 0);
        assert_eq!(private.slots, [0, 1]);
        assert_eq!(f9(private.major), 302);

        // The first heartbeat after the seats: f4 = W0 + P of their ratings.
        let instance = registry.instance_mut(world).unwrap();
        let _ = path::begin(instance, &plan(0, 126, 13), &ground(), now);
        let target = RatingData::builtin().target_at(rating::Part::Path, 126, run3.path);
        let f4 = loop {
            now += Duration::from_millis(40);
            let events = registry.tick(now);
            let scalars = deltas_of(&events, ALICE)
                .into_iter()
                .flat_map(|d| d.changes);
            let f4 = scalars
                .filter_map(|change| match change {
                    ServiceChange::Scalars(fields) => value(&fields, 4),
                    _ => None,
                })
                .next();
            if let Some(f4) = f4 {
                break f4;
            }
        };
        assert_eq!(f4, SVal::F64(f64::from(target)));

        // The postpath at T.f8 0.77347: f3 to the bit, f14 +1, the path end at the Paragon step.
        let instance = registry.instance_mut(world).unwrap();
        let state = instance.delve.as_mut().unwrap().service_mut().state_mut();
        state.tiers[0].f8 = 0.77347;
        let mut events = hooks::on_postpath(instance, 0, now);
        events.extend(hooks::flush_service(instance));
        let (op1, fields) = entry(&deltas_of(&events, ALICE), 0, alice).unwrap();
        assert!(!op1);
        assert_eq!(value(&fields, 3), Some(SVal::F32(5880.5615)));
        assert_eq!(value(&fields, 14), Some(SVal::Int(1)));
        assert_eq!(rated(&events, ALICE), [Pair::new(5880.5615, 5968.936)]);
        let xp_data = instance.content().data.tuning().xp.clone();
        let end = xp_data.slowed(0.03 * 2_907_000.0);
        assert_eq!(gained(&events, alice), [end]);
        assert_eq!(gained(&events, bob), [end]);

        // The late kill, 254.323 s into the fight: f4 to the bit, f9 +1, f14 +3.
        let delve = instance.delve.as_mut().unwrap();
        let now_ms = path::unix_ms(delve, now);
        delve.service_mut().state_mut().tiers[0].boss_start_ms = now_ms - 254_323;
        let mut events = hooks::on_boss_death(instance, 0, EntityId(999), now);
        events.extend(hooks::flush_service(instance));
        let (_, fields) = entry(&deltas_of(&events, ALICE), 0, alice).unwrap();
        assert_eq!(numbers(&fields), [4, 9, 14]);
        assert_eq!(value(&fields, 4), Some(SVal::F32(5955.0957)));
        assert_eq!(value(&fields, 9), Some(SVal::Int(302)));
        assert_eq!(value(&fields, 14), Some(SVal::Int(4)));
        assert_eq!(rated(&events, ALICE), [Pair::new(5880.5615, 5955.0957)]);

        // The next record: a copy without f2, f5 and f6 a step on.
        let delve = instance.delve.as_mut().unwrap();
        delve
            .plans_mut()
            .set(&DelveData::builtin().plan, plan(1, 23, 7));
        let events = super::super::record::append(instance, 0, now);
        let (op1, fields) = entry(&deltas_of(&events, ALICE), 1, alice).unwrap();
        assert!(op1);
        assert!(!numbers(&fields).contains(&2));
        assert_eq!(value(&fields, 5), Some(SVal::Int(291)));
        assert_eq!(value(&fields, 6), Some(SVal::Int(299)));
        assert_eq!(value(&fields, 9), Some(SVal::Int(302)));

        // A boss dead within its knee at depth 23: S 1, E 1, no f4 and nothing told.
        let delve = instance.delve.as_mut().unwrap();
        let now_ms = path::unix_ms(delve, now);
        delve.service_mut().state_mut().tiers[1].boss_start_ms = now_ms - 1_000;
        let mut events = boss_died(instance, 1, now);
        events.extend(hooks::flush_service(instance));
        let (_, fields) = entry(&deltas_of(&events, ALICE), 1, alice).unwrap();
        assert_eq!(numbers(&fields), [9, 14]);
        assert!(rated(&events, ALICE).is_empty());

        // No path end below zone 12.
        assert!(xp::path_end(instance, 1).is_empty());

        // Path kills: floor(0.2 × xp.kill) and its bonus, each at about its observed share.
        let shares: [(u8, &[(u32, f64)]); 4] = [
            (1, &[(2, 0.04), (4, 0.87), (5, 0.09)]),
            (7, &[(16, 0.42), (18, 0.58)]),
            (12, &[(32, 0.05), (34, 0.95)]),
            (13, &[(34, 1.0)]),
        ];
        for (zone, want) in shares {
            let mut seen: BTreeMap<u32, f64> = BTreeMap::new();
            for mob in 0..1_000 {
                let got = xp::official_kill(instance, ALICE, EntityId(10_000 + mob), MOB, zone);
                *seen.entry(got as u32).or_default() += 0.001;
            }
            for (got, share) in &seen {
                let want = want.iter().find(|(amount, _)| amount == got);
                let near = want.is_some_and(|(_, want)| (share - want).abs() < 0.04);
                assert!(near, "zone {zone}: {seen:?}");
            }
        }
        assert_eq!(
            xp::official_kill(instance, ALICE, EntityId(5), "npc/none", 12),
            0.0
        );

        // The boss's by zone, geometric between the rows, flat past them; its grant slowed.
        let delve = instance.delve.as_mut().unwrap();
        delve.lair.tiers.get_mut(&0).unwrap().boss = Some(EntityId(777));
        let boss = |instance: &Instance, zone| {
            xp::official_kill(instance, ALICE, EntityId(777), MOB, zone)
        };
        let want = [
            (1, 144.0),
            (7, 3168.0),
            (10, 7952.0),
            (12, 14688.0),
            (13, 16157.0),
            (15, 16157.0),
        ];
        for (zone, want) in want {
            assert_eq!(boss(instance, zone), want, "zone {zone}");
        }
        let events = xp::kill(instance, ALICE, EntityId(777), MOB, 12, 1);
        assert_eq!(gained(&events, alice), [xp_data.slowed(14_688.0)]);
    }
}
