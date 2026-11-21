//! Watering, growing and harvesting by hand and by riding (the gardening design's sections 5
//! and 6).
//!
//! A watering can's or the Insta-Grower's use is a hold, begun as a key's is
//! (`crate::world::actions`; the gardening design's U5): troved answers its begin with nothing,
//! and once its item's hold time (0x3AE or 0x1C6 s1 f0) and tuning.yaml's
//! `gardening.hold_slack_ms` have passed, or its client ends it after the hold time, the item does
//! its work ([`trove_world::Registry::finish_hold`]) and one is taken when the can is used up
//! (0x3AE s2 f6) or an Insta-Grower was used (ours: only when it watered or grew something, as the
//! client begins a can's use only with a plant to water, FACT `FUN_140680440`; an Insta-Grower
//! only when a sprout grew). OBSERVED once for a golden can (the 103-463 water capture): no
//! answer to the begin, the water and the can taken about 3.0 s after the begin reached the
//! server, and no End after the full hold, so the due timer is what finishes a completed hold.
//! An End more than a tick ([`TICK`]) before the hold time calls it off (OBSERVED: one at 0.89 s
//! watered nothing and took no can); one within it counts as done, as a vault key's does (ours).
//! tuning.yaml puts the slack at 0, as the capture's timing gives (one sample): the client began
//! half a round trip before troved hears of it, so its own channel is done first. The item's
//! work goes out joined ([`WorldHost::route_joined`]), an Insta-Grower's upkeep entities with it.
//!
//! A ridden conveyance's riding abilities that hold a 0x3A4 water (s1 f4 false) or harvest (true)
//! as their rider moves: each at most once its period (s1 f3, 0.5 s on the waterer and harvester
//! mounts, FACT), its finder's box (0x1B0, whole size, the offset turned by the rider's facing,
//! the box not) swept from where it last acted to where the rider is ([`Reach::swept`], at most
//! tuning.yaml's `gardening.max_sweep_steps` boxes), so a fast rider skips no plant.
//!
//! The Loot key on a ready plant of the player's own lot names its upkeep entity in a
//! `BeginOrQueueInteraction` (INFERRED, the gardening design's section 6), which harvests it
//! ([`trove_world::Registry::harvest`]) with no answer but the plant's change and its loot.

use std::time::{Duration, Instant};

use tracing::debug;
use trove_content::tables::{ItemDef, MeleeShape, Prefabs};
use trove_store::Store;
use trove_world::garden::Reach;
use trove_world::inventory::ContainerKind;
use trove_world::mobs::TICK;
use trove_world::{EntityId, Position};

use super::{SessionId, WorldHost};

/// A watering can's or the Insta-Grower's hold under way (module docs).
#[derive(Debug, Clone, Copy)]
pub(super) struct Hold {
    /// The item held, as its begin named it.
    item: EntityId,
    /// Its interaction.
    counter: i64,
    /// When its item's hold time is over.
    full: Instant,
    /// When it ends unless its client ends it first.
    due: Instant,
}

/// A ridden conveyance's riding ability that waters or harvests (module docs).
#[derive(Debug, Clone)]
pub(super) struct Tender {
    /// The ability's path, what the plants' 0x3A2 lists it by.
    source: String,
    /// Whether it harvests, else it waters.
    harvests: bool,
    /// Its finder's box: whole size and offset.
    size: [f32; 3],
    offset: [f32; 3],
    /// How often it acts.
    period: Duration,
    /// When it last acted and where its rider stood.
    last: Option<(Instant, [f32; 3])>,
}

/// The tenders of `conveyance`'s riding abilities (module docs).
pub(super) fn tenders(conveyance: Option<&ItemDef>, prefabs: &Prefabs) -> Vec<Tender> {
    let abilities = conveyance.into_iter().flat_map(|c| &c.riding_abilities);
    let tender = |path: &String| {
        let prefab = prefabs.get(path)?;
        let effect = prefab.gardening?;
        let finder = prefab.finder.as_ref()?;
        let Some(MeleeShape::Box { size }) = finder.shape else {
            return None;
        };
        Some(Tender {
            source: prefab.path.clone(),
            harvests: effect.harvests,
            size,
            offset: finder.offset,
            period: Duration::try_from_secs_f32(effect.period).unwrap_or_default(),
            last: None,
        })
    };
    abilities.filter_map(tender).collect()
}

impl WorldHost {
    /// `session`'s player began at `now` the interaction `counter` with its item `item`: a hold
    /// when the item is a watering can or the Insta-Grower it holds (module docs), which replaces
    /// one under way. `false` for any other item.
    pub(super) fn begin_hold(
        &mut self,
        session: SessionId,
        item: EntityId,
        counter: i64,
        now: Instant,
    ) -> bool {
        let content = self.registry.content();
        let held = (self.registry.inventory(session)).and_then(|held| held.find(item));
        let def = held.and_then(|(_, _, slot)| content.items.get(&slot.item.prefab));
        let can = def.and_then(|def| def.watering.map(|can| can.hold));
        let hold = can.or_else(|| def?.insta_grower.map(|grower| grower.hold));
        let Some(hold) = hold.and_then(|hold| Duration::try_from_secs_f64(hold).ok()) else {
            return false;
        };
        let slack = content.data.tuning().gardening.hold_slack_ms;
        let full = now + hold;
        let due = full + Duration::from_millis(slack);
        let Some(member) = self.members.get_mut(&session) else {
            return false;
        };
        member.hold = Some(Hold {
            item,
            counter,
            full,
            due,
        });
        true
    }

    /// `session`'s player's client ended the interaction `counter`: a hold it names ends, done
    /// when its hold time is over within a tick, else called off (module docs).
    pub(super) fn end_hold(&mut self, store: &mut Store, session: SessionId, counter: i64) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let Some(hold) = member.hold.take_if(|hold| hold.counter == counter) else {
            return;
        };
        let now = Instant::now();
        if now + TICK >= hold.full {
            self.finish_hold(store, session, hold.item, now);
        }
    }

    /// The holds due by `now` done (module docs).
    pub(super) fn finish_holds(&mut self, store: &mut Store, now: Instant) {
        let due: Vec<(SessionId, EntityId)> = (self.members.iter_mut())
            .filter_map(|(&session, member)| {
                let hold = member.hold.take_if(|hold| hold.due <= now)?;
                Some((session, hold.item))
            })
            .collect();
        for (session, item) in due {
            self.finish_hold(store, session, item, now);
        }
    }

    /// `session`'s player's hold of its item `item` done at `now`: the item's work, then one
    /// taken when it is used up (module docs). Nothing for an item it no longer holds.
    fn finish_hold(&mut self, store: &mut Store, session: SessionId, item: EntityId, now: Instant) {
        let held = (self.registry.inventory(session)).and_then(|held| held.find(item));
        let kept = held
            .filter(|(bag, ..)| !matches!(bag, ContainerKind::Deleted | ContainerKind::Overflow));
        let Some((bag, at, slot)) = kept else {
            return;
        };
        let path = slot.item.prefab.clone();
        let content = std::sync::Arc::clone(self.registry.content());
        let used_up = (content.items.get(&path))
            .is_some_and(|def| def.watering.is_none_or(|can| can.used_up));
        let Some(events) = self.registry.finish_hold(session, &path, now) else {
            return;
        };
        self.count_plants(session, &events);
        self.route_joined(events);
        let account = self.members.get(&session).map(|member| member.account);
        let (Some(account), true) = (account, used_up) else {
            return;
        };
        let starter = self.entry.starter_items();
        match (self.registry).take_items(store, account, bag, at, 1, &starter) {
            Ok(change) => _ = self.route(change.events, None),
            Err(error) => debug!(%error, "a used-up garden item was not taken"),
        }
    }

    /// `session`'s player, riding, stands at `at` facing `yaw` at `now`: each of its conveyance's
    /// tenders due acts, over its way since it last acted (module docs).
    pub(super) fn tend_by_riding(
        &mut self,
        session: SessionId,
        at: Position,
        yaw: f32,
        now: Instant,
    ) {
        let content = self.registry.content();
        let most = content.data.tuning().gardening.max_sweep_steps;
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let to = [at.x, at.y, at.z];
        let mut acts = Vec::new();
        for tender in &mut member.tenders {
            if (tender.last).is_some_and(|(when, _)| now < when + tender.period) {
                continue;
            }
            let from = tender.last.map_or(to, |(_, from)| from);
            tender.last = Some((now, to));
            let reach = Reach::swept(from, to, tender.offset, yaw, tender.size, most);
            acts.push((tender.source.clone(), tender.harvests, reach));
        }
        for (source, harvests, reach) in acts {
            let events = if harvests {
                let harvest = self
                    .registry
                    .harvest(session, |pos, _| reach.meets(pos), now);
                harvest.unwrap_or_default()
            } else {
                self.registry.water(session, &source, &reach, now)
            };
            self.count_plants(session, &events);
            self.route(events, None);
        }
    }
}
