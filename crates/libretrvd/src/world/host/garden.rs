//! Watering, growing and harvesting by hand and by riding.
//!
//! A watering can's or the Insta-Grower's use is a hold, begun as a key's is
//! (`crate::world::actions`): trvd answers its begin with nothing,
//! and once its item's hold time (0x3AE or 0x1C6 s1 f0) and tuning.yaml's
//! `gardening.hold_slack_ms` have passed, or its client ends it after the hold time, the item does
//! its work ([`libretrv_world::Registry::finish_hold`]) and one is taken when the can is used up
//! (0x3AE s2 f6) or an Insta-Grower was used (ours: only when it watered or grew something, as the
//! client begins a can's use only with a plant to water, FACT `FUN_140680440`; an Insta-Grower
//! only when a sprout grew). OBSERVED once for a golden can (the 103-463 water capture): no
//! answer to the begin, the water and the can taken about 3.0 s after the begin reached the
//! server, and no End after the full hold, so the due timer is what finishes a completed hold.
//! An End more than a tick ([`TICK`]) before the hold time calls it off (OBSERVED: one at 0.89 s
//! watered nothing and took no can); one within it counts as done, as a vault key's does (ours).
//! tuning.yaml puts the slack at 0, as the capture's timing gives (one sample): the client began
//! half a round trip before trvd hears of it, so its own channel is done first. The item's
//! work goes out joined ([`WorldHost::route_joined`]), an Insta-Grower's upkeep entities with it.
//!
//! A ridden conveyance's riding abilities that hold a 0x3A4 water (s1 f4 false) or harvest (true)
//! as their rider moves: each at most once its period (s1 f3, 0.5 s on the waterer and harvester
//! mounts, FACT), its finder's box (0x1B0, whole size, the offset turned by the rider's facing,
//! the box not) swept from where it last acted to where the rider is ([`Reach::swept`], at most
//! tuning.yaml's `gardening.max_sweep_steps` boxes), so a fast rider skips no plant.
//!
//! A chosen ally whose effects list one the same way acts as the player moves, ridden or not: the
//! Harvester's `pet_garden_harvester` (FACT, the install: 0x3A4 harvests every 0.1 s, its finder a
//! sphere of radius 2 about its wearer, raised 0.5), its sphere taken as the box about it (ours).
//!
//! The Loot key on a ready plant of the player's own lot names its upkeep entity in a
//! `BeginOrQueueInteraction` (INFERRED), which harvests it
//! ([`libretrv_world::Registry::harvest`]) with no answer but the plant's change and its loot.
//!
//! A club's world's garden (libretrv_world::club_garden) tells more: each think, its log
//! entries go to the club, its `gardeningservice` lists to every player of the world and a
//! player's changed records to its own 0x3A0, all written whole (`crate::protocol::garden`); the
//! entry carries the service in the hub's service's place, and a player's records follow its
//! load. `TouchGardening (int64 interactive)` on the own 0x3A0 makes or rolls the record
//! (FACT `FUN_140681310`).

use std::time::{Duration, Instant};

use libretrv_content::tables::{ItemDef, MeleeShape, Prefabs};
use libretrv_store::{Store, WorldId};
use libretrv_world::garden::Reach;
use libretrv_world::mobs::TICK;
use libretrv_world::{EntityId, Position, WorldContent};
use tracing::debug;

use super::{Delivery, SessionId, WorldHost};
use crate::protocol::garden::{
    GARDEN_RECORDS, GARDEN_SERVICE, garden_records_body, garden_service_body, whole_update,
};

/// The world service a club's world's garden is listed in (FACT, the hub entry's).
const GARDEN_SERVICE_NAME: &str = "gardeningservice";

/// A watering can's or the Insta-Grower's hold under way (module docs).
#[derive(Debug, Clone, Copy)]
pub(super) struct Hold {
    /// The item held, as its begin named it.
    item: EntityId,
    counter: i64,
    /// When its item's hold time is over.
    full: Instant,
    /// When it ends unless its client ends it first.
    due: Instant,
}

/// A ridden conveyance's riding ability or a chosen ally's effect that waters or harvests (module
/// docs).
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
    tenders_of(
        conveyance.into_iter().flat_map(|c| &c.riding_abilities),
        prefabs,
    )
}

/// The tenders of the effects the ally collectable `ally` lists (module docs).
pub(super) fn ally_tenders(ally: &str, content: &WorldContent) -> Vec<Tender> {
    let listed = content
        .abilities
        .get(ally)
        .and_then(|ally| ally.worn_effects());
    tenders_of(
        listed.iter().flat_map(|list| &list.effects),
        &content.prefabs,
    )
}

/// The tenders of the prefabs at `paths` that water or harvest, a box finder's box, a sphere's
/// the box about it (module docs).
fn tenders_of<'a>(paths: impl Iterator<Item = &'a String>, prefabs: &Prefabs) -> Vec<Tender> {
    let tender = |path: &String| {
        let prefab = prefabs.get(path)?;
        let effect = prefab.gardening?;
        let finder = prefab.finder.as_deref()?;
        let size = match finder.shape {
            Some(MeleeShape::Box { size }) => size,
            Some(MeleeShape::Sphere { radius }) => [2.0 * radius; 3],
            _ => return None,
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
    paths.filter_map(tender).collect()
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
        let held = (self.registry.inventory(session)).and_then(|held| held.usable(item));
        let Some((bag, at, slot)) = held else {
            return;
        };
        let path = slot.item.prefab.clone();
        let used_up = (self.registry.content().items.get(&path))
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

    /// The entry's `gardeningservice` entity, if it holds one.
    fn garden_service(&self) -> Option<u64> {
        let named = |name: &Option<String>| name.as_deref() == Some(GARDEN_SERVICE_NAME);
        let mut services = self.entry.services();
        services
            .find(|service| named(&service.name))
            .map(|service| service.id)
    }

    /// What the entry of `world`, a club's, shows in the gardening service's place: its
    /// listing (module docs); `None` for any other world.
    pub(super) fn garden_entry_body(&self, world: WorldId) -> Option<(u64, u64, Vec<u8>)> {
        let listing = self.registry.instance(world)?.club_garden_listing()?;
        let service = self.garden_service()?;
        Some((service, GARDEN_SERVICE, garden_service_body(&listing)))
    }

    /// What the club gardens did since the last think, told (module docs).
    pub(super) fn follow_club_gardens(&mut self) {
        let news = self.registry.take_garden_news();
        if news.is_empty() {
            return;
        }
        let now = self.registry.wall_ms(Instant::now());
        for (world, club, news) in news {
            if !news.logs.is_empty() {
                let at = |mut entry: libretrv_world::clubs::LogEntry| {
                    entry.at_ms = now;
                    entry
                };
                self.club_log(club, news.logs.into_iter().map(at).collect());
            }
            let present: Vec<(SessionId, libretrv_store::AccountId)> = (self.members.iter())
                .filter(|(session, _)| self.registry.world_of(**session) == Some(world))
                .map(|(&session, member)| (session, member.account))
                .collect();
            if news.listed
                && let Some((service, wire, body)) = self.garden_entry_body(world)
            {
                let update = whole_update(service, wire, &body);
                for &(session, _) in &present {
                    self.deliver_frame(session, vec![update.clone()], Delivery::Reliable);
                }
            }
            for (session, account) in present {
                if news.records.contains(&account) {
                    self.garden_records_told(session);
                }
            }
        }
    }

    /// `session`'s player's records of its club's world's plants that are not shared, to its own
    /// 0x3A0 (module docs); nothing outside a club's world or with no record.
    pub(super) fn garden_records_told(&mut self, session: SessionId) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (entity, account) = (member.entity, member.account);
        let world = self.registry.world_of(session);
        let instance = world.and_then(|world| self.registry.instance(world));
        let Some(instance) = instance.filter(|instance| instance.club_garden_listing().is_some())
        else {
            return;
        };
        let records = instance.club_records(account);
        if records.is_empty() {
            return;
        }
        let body = garden_records_body(&records);
        let update = whole_update(entity.0, GARDEN_RECORDS, &body);
        self.deliver_frame(session, vec![update], Delivery::Reliable);
    }

    /// `TouchGardening` of `session`'s player naming the plant interactive `interactive`
    /// (module docs): its record told when it changed.
    pub(crate) fn touch_gardening(&mut self, session: SessionId, interactive: i64) {
        let Ok(entity) = u64::try_from(interactive) else {
            return;
        };
        if self
            .registry
            .touch_gardening(session, EntityId(entity), Instant::now())
        {
            self.follow_club_gardens();
        }
    }

    /// `session`'s player stands at `at` facing `yaw` at `now`: each of its conveyance's tenders
    /// while it rides and its ally's due acts, over its way since it last acted (module docs).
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
        for tender in member.tenders.iter_mut().chain(&mut member.ally_tenders) {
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
