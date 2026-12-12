//! A player's craft: the crafting window's requests, the station they name, and what the player
//! is told and the store keeps.
//!
//! The client opens a station's window itself (FACT `FUN_14026e5a0`) and the official server
//! answered the interaction with nothing (OBSERVED), so a station's interaction stays unanswered,
//! as a chest's does ([`WorldHost::world_interaction`]). Its `BeginCrafting (recipe, count,
//! station)` names the station by its entity id, which [`WorldHost::station_at`] resolves in the
//! player's world: a placed object, by its prefab in the install's stations, or a spawn of the
//! hub entry, by its own 0x98 and 0x7A where it carries them inline (the entry's form B, whose
//! lists can differ from the install's: the featured bench) and by its prefab otherwise (form A).
//! A forge or a Loot Collector is found alike by its 0x124, and the client opens its window too
//! (FACT `FUN_140252690`), where trvd serves it ([`serves`]).
//! libretrv-world checks the craft and runs it on its tick ([`libretrv_world::Registry::begin_craft`]);
//! a refusal answers nothing, as the client has no message for one (FACT), and is logged by its
//! reason.
//!
//! The player alone is told, at its tick, through the encode table ([`frame`]): its start, each
//! tick that made items (their containers' deltas with 0x7A's), and its end, a completed craft's
//! led by `$Crafting_Complete` ([`protocol::crafting_update`]). `Interrupt ()` ends the craft
//! after the items due ([`libretrv_world::Registry::interrupt_craft`]). `PurchaseFeaturedCraftable`
//! buys nothing, its price and the official answer being UNKNOWN, and is answered with
//! 0x7A's field 17 cleared, which the client set itself and would otherwise wait on (FACT
//! `FUN_1407576e0`).

use std::sync::Arc;

use libretrv_codec::RawMessage;
use libretrv_content::binfab;
use libretrv_content::tables::upgrade_station;
use libretrv_content::tables::{ItemCatalog, MasteryGrant, RecipeItem, Station, StationBook};
use libretrv_entity::{ComponentView, UpdateView, Val};
use libretrv_store::{AccountId, Actor, Store};
use libretrv_world::inventory::InventoryUpdate;
use libretrv_world::{CraftEnd, CraftRequest, Crafting, EntityId, Outgoing, Position};
use tracing::{debug, error, warn};

use super::{Delivery, ProgressRefusal, SessionId, WorldEvent, WorldHost, unlocks};
use crate::protocol::{self, CraftingChange, messages as wire};
use crate::world::content::EventSchedule;

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's crafting.
pub(crate) const CRAFTING_KEY: &str = "crafting";

/// The forges whose windows trvd serves, besides the [`DECONSTRUCTORS`]: the Forge, Chaos Forge,
/// Enchanted Forge and Gem Forge, and the geode hub's Companion Trainer and Module Forge, whose
/// upgrades are `super::upgrades`' (OBSERVED: the Module Forge's interaction got no answer). Any
/// other upgrade station's interaction stays cancelled (ours: the Ring Polisher's operations are
/// another system).
const FORGES: [i64; 6] = [
    upgrade_station::FORGE,
    upgrade_station::CHAOS_FORGE,
    upgrade_station::ADVANCED_FORGE,
    upgrade_station::GEM_FORGE,
    upgrade_station::COMPANION_FORGE,
    upgrade_station::MODULE_UPGRADER,
];

/// The stations whose window is the Loot Collector's: the Loot Collector, the Forever Home Finder
/// and the compost bins (FACT, `FUN_140252690` opens UI 0x35C for each).
pub(super) const DECONSTRUCTORS: [i64; 3] = [
    upgrade_station::DECONSTRUCTOR,
    upgrade_station::FOREVER_HOME_FINDER,
    upgrade_station::COMPOST_DECONSTRUCTOR,
];

/// Whether trvd serves `station`'s window: a crafting station's, one of the [`FORGES`], or one of
/// the [`DECONSTRUCTORS`] when `content` has the install's yields.
pub(super) fn serves(station: &Station, content: &libretrv_world::WorldContent) -> bool {
    let kind = station.upgrades.as_ref().map(|upgrades| upgrades.kind);
    let collects = !content.deconstruct.is_empty();
    kind.is_none_or(|kind| FORGES.contains(&kind) || (collects && DECONSTRUCTORS.contains(&kind)))
}

impl WorldHost {
    /// The station `subject` names in `session`'s player's world, where it stands and what it
    /// lists (module docs); `None` for anything else.
    pub(super) fn station_at(
        &self,
        session: SessionId,
        subject: i64,
    ) -> Option<(Position, Station)> {
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        let subject = EntityId(u64::try_from(subject).ok()?);
        let stations = &self.registry.content().stations;
        if let Some(object) = instance
            .objects()
            .find(|object| object.entity == Some(subject))
        {
            let [x, y, z] = protocol::placed_object_position(object.cell.to_array());
            return Some((Position::new(x, y, z), stations.get(&object.path)?.clone()));
        }
        // A delve's lair station (the deconstructor, the shadowkey station; `delves`).
        if let Some((prefab, cell)) = self.hosted_device(session, i64::try_from(subject.0).ok()?) {
            let [x, y, z] = protocol::placed_object_position(cell);
            return Some((Position::new(x, y, z), stations.get(&prefab)?.clone()));
        }
        // A spawn of the world's entry (the hub's or the geode hub's, `WorldHost::entry_spawn`).
        let spawn = self.entry_spawn(session, subject.0)?;
        entry_station(spawn, stations)
    }

    /// `session`'s player's `BeginCrafting (recipe, count, station)` at `now` (module docs),
    /// checked with the recipes it unlocked and what it lacks of the grants
    /// (`super::unlocks`); its start goes out at the next tick.
    pub(crate) fn begin_craft(
        &mut self,
        store: &mut Store,
        session: SessionId,
        recipe: &str,
        count: i64,
        station: i64,
        now: std::time::Instant,
    ) {
        let entity = u64::try_from(station).ok().map(EntityId);
        let station = self.station_at(session, station);
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let owned = store
            .profile()
            .owned_classes(member.account)
            .unwrap_or_default();
        let (content, players) = (Arc::clone(self.registry.content()), self.entry.players());
        let lacks = |result: &RecipeItem| unlocks::lacks(&content, players, member, &owned, result);
        let wall = self.registry.wall_ms(now);
        let (completed, tagged, host) = super::golden_thread::player_tests(member, &content, wall);
        let events = (self.live_events.as_deref()).map(|events| events.at(wall));
        let scheduled = |event: &str, live_only| {
            (events.as_ref()).is_some_and(|events| events.holds(event, live_only))
        };
        let request = CraftRequest {
            recipe,
            count,
            station: (entity.zip(station.as_ref())).map(|(id, (at, station))| (id, *at, station)),
            unlocked: &member.recipes,
            mastery: member.mastery.level,
            lacks: &lacks,
            completed: &completed,
            tagged: &tagged,
            scheduled: &scheduled,
            host: &host,
        };
        match self.registry.begin_craft(session, &request, now) {
            Ok(count) => debug!(session = %session, recipe, count, "a craft begins"),
            Err(refusal) => {
                debug!(session = %session, recipe, %refusal, "a craft refused; nothing answers it");
                self.count_refused(&refusal);
            }
        }
    }

    /// Sets the live events ([`EventSchedule`]): each entry shows them at its time
    /// ([`WorldHost::live_events_body`]) and a craft of an event's recipe is checked by them.
    pub(crate) fn set_live_events(&mut self, events: Option<Arc<EventSchedule>>) {
        self.live_events = events;
    }

    /// The `scheduledeventservice`'s 0x2FA at `now`, the entry's events brought up to it, with
    /// the Chaos Forge's event while it is on ([`WorldHost::chaos_forge_on`]); `None` without
    /// them, when the entry's goes as captured.
    pub(crate) fn live_events_body(&self, now: std::time::Instant) -> Option<Vec<u8>> {
        let events = self.live_events.as_deref()?;
        let wall = self.registry.wall_ms(now);
        let events = events.at(wall);
        let events = if self.chaos_forge_on() {
            events.with_chaos_forge(wall)
        } else {
            events
        };
        Some(events.body())
    }

    /// Turns the Chaos Forge's weekly event on or off (`world.chaos_forge_event`; the hook a
    /// calendar turns by the week): each entry from then shows it live or not
    /// ([`WorldHost::live_events_body`]), and a Chaos Forge forging changes the second stat too
    /// while it is on ([`WorldHost::chaos_event`]).
    pub(crate) fn set_chaos_forge_event(&mut self, on: bool) {
        self.chaos_forge_event = on;
    }

    /// Whether the Chaos Forge's weekly event is on: its switch, or the calendar's Second Stat
    /// Reroll week (data/events.yaml `second_stat_reroll`).
    pub(super) fn chaos_forge_on(&self) -> bool {
        self.chaos_forge_event || self.bonus_on(crate::world::content::Bonus::SecondStatReroll)
    }

    /// The field 0 of the Chaos Forge's event a forging goes by: its value while the event is on
    /// ([`WorldHost::chaos_forge_on`]) and the entries carry the event list ([`EventSchedule`]);
    /// `None` otherwise, as an entry without the list shows no event. A player in a world when the
    /// event turns is told at its next entry (module docs of `live_events`), its forging following
    /// it at once (ours).
    pub(crate) fn chaos_event(&self) -> Option<i64> {
        (self.chaos_forge_on() && self.live_events.is_some())
            .then_some(crate::world::content::CHAOS_FORGE_X)
    }

    /// `session`'s player's `Interrupt ()` at `now`: its craft ends after the items due
    /// ([`libretrv_world::Registry::interrupt_craft`]), and the player is told.
    pub(crate) fn interrupt_craft(
        &mut self,
        store: &mut Store,
        session: SessionId,
        now: std::time::Instant,
    ) {
        let events = self.registry.interrupt_craft(session, now);
        self.route_with_progress(store, events);
    }

    /// `session`'s player's `PurchaseFeaturedCraftable`: nothing bought, 0x7A's field 17 cleared
    /// (module docs).
    pub(crate) fn refuse_featured(&mut self, session: SessionId) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let change = CraftingChange {
            featured: Some(String::new()),
            ..CraftingChange::default()
        };
        let items = &self.registry.content().items;
        match protocol::crafting_update(entity.0, &InventoryUpdate::default(), &change, items) {
            Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Err(error) => error!(%error, "the featured craft's answer could not be built"),
        }
    }

    /// The crafting the store keeps for `account` (module docs).
    pub(super) fn stored_crafting(&self, store: &mut Store, account: AccountId) -> Crafting {
        self.stored_extra(store, account, CRAFTING_KEY)
    }

    /// Writes the crafting of each player whose craft among `events` ended or passed a profession
    /// tier, so a tier pays once, grants what the items made grant ([`WorldHost::grant_crafted`]),
    /// and returns the mastery of the tiers passed ([`WorldHost::tier_mastery`]), for the host to
    /// pay once the crafts are shown.
    pub(super) fn keep_crafts(
        &mut self,
        store: &mut Store,
        events: &[Outgoing],
    ) -> Vec<(SessionId, Vec<MasteryGrant>)> {
        let mut tiers = Vec::new();
        for outgoing in events {
            let WorldEvent::Crafted {
                player, progress, ..
            } = &outgoing.event
            else {
                continue;
            };
            if self
                .members
                .get(&outgoing.to)
                .is_some_and(|member| member.entity == *player)
            {
                self.crafted_objectives(outgoing.to, progress);
            }
            if (progress.end.is_some() || !progress.tiers.is_empty())
                && let Some(member) = self.members.get(&outgoing.to)
            {
                self.keep_crafting(store, outgoing.to, member.account);
            }
            if !progress.tiers.is_empty() {
                tiers.push((outgoing.to, self.tier_mastery(&progress.tiers)));
            }
        }
        self.grant_crafted(store, events);
        tiers
    }

    /// Pays each player the mastery of the profession tiers its craft passed, which
    /// [`WorldHost::keep_crafts`] returned, after the craft's frames, so the client sees the new
    /// skill first.
    pub(super) fn earn_tier_mastery(
        &mut self,
        store: &mut Store,
        tiers: &[(SessionId, Vec<MasteryGrant>)],
    ) {
        for (session, grants) in tiers {
            self.earn_mastery(store, *session, grants);
        }
    }

    /// Writes the crafting of `session`'s player, `account`'s, when it leaves during a craft,
    /// which ends with the leave (`libretrv_world::crafting`).
    pub(super) fn keep_crafting_at_leave(
        &self,
        store: &mut Store,
        session: SessionId,
        account: AccountId,
    ) {
        if self
            .registry
            .crafting(session)
            .is_some_and(Crafting::is_crafting)
        {
            self.keep_crafting(store, session, account);
        }
    }

    /// `account`'s skill in `profession` set to `skill` by `actor` (`crafting.skill`): stored,
    /// audited and told at once in 0x7A field 13; returns whether it was in a world.
    pub(crate) fn set_crafting_skill(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        (profession, skill): (i64, u32),
    ) -> Result<bool, ProgressRefusal> {
        let session = self.session_of_account(account);
        let live = session.and_then(|session| self.registry.crafting(session));
        let session = session.filter(|_| live.is_some());
        let mut crafting = live
            .cloned()
            .unwrap_or_else(|| self.stored_crafting(store, account));
        crafting.set_skill(profession, skill);
        self.store_extra(store, account, CRAFTING_KEY, &crafting)?;
        if let Some(live) = session.and_then(|session| self.registry.crafting_mut(session)) {
            live.set_skill(profession, skill);
        }
        let member = session.and_then(|session| self.members.get(&session));
        if let (Some(session), Some(member)) = (session, member) {
            let change = CraftingChange {
                skills: Some(crafting.skills().to_vec()),
                ..CraftingChange::default()
            };
            let (none, items) = (InventoryUpdate::default(), &self.registry.content().items);
            match protocol::crafting_update(member.entity.0, &none, &change, items) {
                Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
                Err(error) => error!(%error, "a skill's update could not be built"),
            }
        }
        let note = format!("profession {profession} skill {skill}");
        super::progress::audit_progress(store, actor, "crafting.skill", account, &note);
        Ok(session.is_some())
    }

    /// Writes the crafting of `session`'s player, `account`'s, as it is now.
    fn keep_crafting(&self, store: &mut Store, session: SessionId, account: AccountId) {
        let Some(crafting) = self.registry.crafting(session) else {
            return;
        };
        if let Err(error) = self.store_extra(store, account, CRAFTING_KEY, crafting) {
            warn!(account = %account, %error, "the crafting was not stored");
        }
    }
}

impl WorldHost {
    /// The prefab of the station `subject` in `session`'s player's world, found as
    /// [`WorldHost::station_at`] finds it, `prefabs/` and `.binfab` left out, as the objectives'
    /// targets name it (`placeable/crafting/donation/luminopolis_interactive`).
    pub(super) fn station_prefab(&self, session: SessionId, subject: EntityId) -> Option<String> {
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        let object = instance.objects().find(|o| o.entity == Some(subject));
        let prefab = match object {
            Some(object) => object.path.clone(),
            None => match self.hosted_device(session, i64::try_from(subject.0).ok()?) {
                Some((prefab, _)) => prefab,
                None => crate::world::content::spawn_prefab(self.entry_spawn(session, subject.0)?)?,
            },
        };
        let prefab = prefab
            .trim_start_matches("prefabs/")
            .trim_end_matches(".binfab");
        Some(prefab.to_owned())
    }
}

/// The station a spawn of the hub entry is, and where it stands (module docs): a spawn with a path
/// (form A) is its prefab over a bare component list, one without (form B) a whole entity.
fn entry_station(
    spawn: &wire::WorldSpawnEntity,
    stations: &StationBook,
) -> Option<(Position, Station)> {
    const TRANSFORM: u64 = protocol::TRANSFORM_COMPONENT;
    let (station, at) = match spawn.asset_path.as_deref() {
        Some(path) => {
            let overrides = UpdateView::parse_lenient(&spawn.entity).ok()?;
            let at = overrides.component(TRANSFORM).and_then(|t| t.get(0, 0));
            (stations.get(path)?.clone(), at)
        }
        None => {
            let entity = binfab::parse_entity(&spawn.entity).ok()?;
            let at = entity
                .component(TRANSFORM)
                .and_then(|body| ComponentView::parse(TRANSFORM, body).ok()?.get(0, 0));
            (Station::of(&entity)?, at)
        }
    };
    let cell = [spawn.cell_x, spawn.cell_y, spawn.cell_z].map(|v| v.unwrap_or(0) as f32);
    let [x, y, z] = match at {
        Some(Val::Floats(at)) if at.len() == 3 => [at[0], at[1], at[2]],
        _ => cell,
    };
    Some((Position::new(x, y, z), station))
}

/// The frame that tells a player's own client of its craft's `event` (the encode table's
/// `CraftStarted`, `Crafted` and `CraftingReset` rows, module docs); `None` for any other event.
pub(super) fn frame(event: &WorldEvent, items: &ItemCatalog) -> Option<Vec<RawMessage>> {
    let none = InventoryUpdate::default();
    let (player, update, change, completed) = match event {
        WorldEvent::CraftStarted {
            player,
            recipe,
            count,
        } => {
            let change = CraftingChange {
                recipe: Some(recipe.clone()),
                crafting: Some(true),
                left: Some(i64::from(*count) - 1),
                done: Some(0),
                ..CraftingChange::default()
            };
            (player, &none, change, false)
        }
        WorldEvent::Crafted {
            player,
            update,
            progress,
            ..
        } => {
            let (count, done) = (i64::from(progress.count), i64::from(progress.done));
            let ended = progress.end.is_some();
            let change = CraftingChange {
                crafting: ended.then_some(false),
                left: Some(if ended { -1 } else { count - 1 - done }),
                done: Some(done),
                skills: progress.skills.map(|skills| skills.to_vec()),
                histories: progress.histories.clone(),
                all_time: progress.all_time.clone(),
                ..CraftingChange::default()
            };
            (
                player,
                update,
                change,
                progress.end == Some(CraftEnd::Completed),
            )
        }
        WorldEvent::CraftingReset { player, histories } => {
            let change = CraftingChange {
                histories: histories.clone(),
                ..CraftingChange::default()
            };
            (player, &none, change, false)
        }
        _ => return None,
    };
    let built = match protocol::crafting_update(player.0, update, &change, items) {
        Ok(built) => built,
        Err(error) => {
            // The deltas are checked by the host's tests; this is a bug.
            error!(%error, "a craft's update could not be built");
            return None;
        }
    };
    Some(if completed {
        vec![protocol::crafting_complete(), built]
    } else {
        vec![built]
    })
}
