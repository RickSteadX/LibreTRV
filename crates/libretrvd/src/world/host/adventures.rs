//! The adventures in the worlds: each player's [`Adventurer`] (`libretrv_world::adventures`), kept
//! in its profile's `extra` ([`ADVENTURES_KEY`]) and cached on its member from the join, its own
//! 0x23A at the entry and in deltas (`protocol::objectives`), and the givers.
//!
//! A giver is any NPC whose prefab holds an `AdventureSourceComponent` (0x336), the install's
//! ([`libretrv_content::tables::Activities::sources`]): a hub entry's spawn (OBSERVED its s1.0
//! filled on the hub's 12 givers), a placed object of the world (an outpost's) or a delve's NPC
//! born in its lair (the cannot-advance one, OBSERVED run 3: a `RequestAdventure` to it; its spawn
//! held 0x336). Each one offers what is drawn from its prefab's pool by its entity id and the
//! turn of its rotation (s1.2, FACT 54,000 s on the outposts' and the hub's givers;
//! [`placed_offer`]): a placed one and a delve's in its spawn ([`WorldHost::delve_giver_offer`]),
//! an entry's in an update of its 0x336 once its player is in play ([`WorldHost::tell_givers`];
//! the capture's own s1.0 stays only on a prefab of no pool), and every one shown again at each
//! turn and each change of the yearly events on ([`WorldHost::follow_givers`]). A yearly event's
//! giver off its event, and a giver of an event daily (category 8) no event trvd runs names, the
//! hub captures' capybara and October 2021 puppies among them (G10), offer nothing: an empty
//! s1.0. The client prompts only for a giver whose s1.0 names one (FACT `FUN_1405f5da0`). Its
//! `BeginOrQueueInteraction` stays unanswered: the client
//! opens the dialog itself from the 0x336 and asks with `RequestAdventure (id, giver)` (OBSERVED,
//! c1: no answer to the begin, the request 1.1 s later; FACT `FUN_1403c19b0`).
//!
//! The requests and their answers, each one own update (OBSERVED forms, module docs of
//! `protocol::objectives`): an accept answers f6 op 1 (and f8 op 3 for one done before), a
//! `TrackObjective` f9, a `RemoveObjective` f6 op 3, a `SetHidden` f6 op 2 of the base's f1; a
//! refused accept a line the player sees (`quest_ledger`): the client refuses its own cases first
//! (FACT `FUN_140723630`), so a refusal that reaches trvd is one the client believed taken. Every
//! change of the record goes through its owner, the `quest_ledger`. Play moves the held adventures
//! ([`WorldHost::adventure_event`]) where the player stands (its biome; a delve's world the zone
//! `delve`, data/adventures.yaml `zone_aliases`): a kill, a quest chest, items that reach the bag,
//! a catch; each step is told at once (f6 op 2). A delve boss's death credits its quest
//! (`delve_boss_<boss>`) to every player of its world, and what it meets completes in the death's
//! frame, after the kill's experience ([`WorldHost::delve_quests_done`]; OBSERVED run 4 T115:
//! `adv_daily_delve_bosses` there). At each tick ([`WorldHost::follow_adventures`]) a player's new
//! day is told (f11), an adventure whose time ended goes (f6 op 3), and each one met is completed:
//! `OnCompletedObjective`, the claim's goods, then one update of 0x23A and the claim's receipt
//! (OBSERVED order, the hub-world golden), the record its give's mark. Its Adventurine is raised
//! by the player's AdventurineGainBoost (data/adventures.yaml, INFERRED base); its donation is
//! used on grant (`bag`). Past the category's daily cap nothing is paid (INFERRED).
//!
//! An adventure crystal (an item holding 0x336 and 0x62 f23) is a giver in the player's bag; its bag
//! body shows the offer (`protocol::inventory`). Its use gets no answer: the source's begin takes
//! the authority's branch only for an item no player holds, and for one in the bag the client asks
//! the player itself, its YES a `RequestAdventure (id, the item's id)` and its NO nothing (FACT
//! `FUN_1405f6130`). That request accepts the adventure, the item its giver, then takes the item
//! (ours: OBSERVED aw, the accept 108 ms after the YES, n=1; the take then INFERRED).
//!
//! The record is written at each request, completion and end, play's steps at most 30 s later,
//! and at the leave (`quest_ledger`).
//!
//! The Geode caves' events (`libretrv_world::geode::CaveEvent`, each cave's outbox, and the hub
//! stations' upgrades) are read at each tick ([`WorldHost::follow_caves`]): they move the Geodian
//! Guild's and the Geodian thread's objectives (a critter its carer tended or opened for its
//! treasure dying a `cavecritter` kill, OBSERVED Gabbro's 15 = 11 tends + 4 treasure deaths; an
//! entry `requestWorld Discovery`; a tool's use `interacted`, matched by the tool's prefab while
//! the step is held; an upgrade `upgradepath`) and every Geode counter (data/metrics.yaml). The
//! Guild's and the thread's completions pay a fixed class experience per point of field 11
//! (data/adventures.yaml `experience.per_unit`).
//!
//! While a yearly event runs (data/events.yaml, data/adventures.yaml `events`), the hub stands its
//! daily givers as the server's objects, those its entry spawns already aside, and takes them away
//! after; every player's completions hold its gates, which the givers' visibility asks for, told at
//! once ([`WorldHost::follow_event_adventures`]). With the
//! calendar on (`world.calendar`, whose weekly bonuses the crystals follow), a game day's first
//! entry pays that weekday's crystal's claim, and so does the day's start while the player plays
//! ([`WorldHost::login_crystal`]). The crystal is used on grant (`bag`): no bag holds it, and its
//! use holds its 24-hour adventure ([`WorldHost::hold_granted`]), in the entry or in the claim's
//! frame (ours: OBSERVED as one update after the entry, the receipt and the hold, no bag add).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_content::tables::{
    Activities, Activity, AdventureSource, activity_category, prefab_key,
};
use libretrv_entity::Val;
use libretrv_store::{AccountId, Store, WorldId, WorldKind};
use libretrv_world::adventures::{Adventurer, AdventuresData, Event, Held, Refusal};
use libretrv_world::delves::events::{DelveEvent, Part};
use libretrv_world::delves::lair::LairPart;
use libretrv_world::dungeon_runs::ChestRole;
use libretrv_world::geode::{CaveEvent, stations};
use libretrv_world::golden_thread::ThreadData;
use libretrv_world::{EntityId, Instance, MobView, ObjectSpec, Outgoing, SessionId, WorldEvent};
use tracing::{debug, info, warn};

use super::golden_thread::fixed_done;
use super::{Delivery, WorldHost};
use crate::protocol::objectives::{self, SOURCE_COMPONENT};
use crate::protocol::{delta_update, entity_update};
use crate::world::content::{Claiming, spawn_components, spawn_prefab, splitmix64};

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's adventures.
pub(crate) const ADVENTURES_KEY: &str = "adventures";

/// The milliseconds of a day.
const DAY_MS: i64 = 24 * 3_600_000;

/// The yearly events whose daily adventures the players and the hub here were last shown
/// ([`WorldHost::follow_event_adventures`]): those whose gates the players hold and those whose
/// givers the hub stands; `None` before the first.
#[derive(Debug, Default)]
pub(super) struct EventsShown {
    gates: Option<Vec<String>>,
    givers: Option<Vec<String>>,
}

/// How far each live Geode cave's outbox was read ([`WorldHost::follow_caves`]), by its world:
/// the outbox is read, not emptied, so that its other readers still see what it told (ours).
#[derive(Debug, Default)]
pub(super) struct CavesRead(BTreeMap<WorldId, usize>);

/// Which of its offers a giver whose offer stands `rotation` seconds (its 0x336 s1.2) shows at
/// `now` (Unix ms): its offers turn at each whole multiple of the rotation since the epoch, the
/// same moment for every giver of one rotation (ours: FACT only the 54,000 s the outposts' and the
/// hub's givers hold); always the first for a giver of no rotation (s1.2 0 or less, OBSERVED on
/// Yoshimi).
fn offer_turn(rotation: f64, now: i64) -> u64 {
    let ms = rotation * 1000.0;
    if ms.is_nan() || ms < 1.0 {
        return 0;
    }
    // The ms of a few centuries at most: the conversions are exact enough to find the turn.
    (now as f64 / ms).floor().max(0.0) as u64
}

/// The adventure the giver `entity` of `source` offers at `now` (Unix ms)
/// ([`AdventureSource::drawn`]): drawn from its pool by its entity id and the turn of its
/// rotation `now` falls in ([`offer_turn`]), the same to every player, in its spawn
/// ([`protocol::objectives::offer_component`]) as at its `RequestAdventure`, and another draw at
/// each turn (FACT, s1.2: 54,000 s on the outposts' and the hub's givers).
pub(super) fn placed_offer(source: &AdventureSource, entity: EntityId, now: i64) -> Option<&str> {
    let turn = offer_turn(source.rotation, now);
    source.drawn(splitmix64(entity.0 ^ splitmix64(turn)))
}

/// What each giver was last told offering ([`WorldHost::follow_givers`]): when, and the yearly
/// events on then.
#[derive(Debug, Default)]
pub(super) struct GiversTold {
    at: i64,
    events: Vec<String>,
}

/// The prefab of the delve NPC `entity` of `instance` (the discovery and cannot-advance NPCs a
/// lair's boss death bears, `libretrv_world::delves::lair`): a delve birth's kind is its prefab
/// ([`libretrv_world::delves::births`]); `None` for any other mob or entity.
pub(super) fn delve_npc(instance: &Instance, entity: EntityId) -> Option<&str> {
    let mob = instance.mob(entity).filter(|mob| mob.delve.is_some())?;
    Some(mob.kind.as_str())
}

/// The world zones `instance` stands its player at `biome` in, as adventures' `zonetag`s name
/// them (data/adventures.yaml `zone_aliases`): the biome's name, and a delve's world its kind's,
/// `delve`, which `Delve Objective` names.
fn zones(instance: Option<&Instance>, biome: Option<&'static str>) -> Vec<&'static str> {
    let delve = instance.is_some_and(|instance| instance.world().kind == WorldKind::Delve);
    let kind = delve.then_some(WorldKind::Delve.as_str());
    biome.into_iter().chain(kind).collect()
}

/// The step updates of the adventures `moved` (ids with their progress) of `adventurer`, the own
/// entity `own`'s: a one-shot met (an interaction, a window, a world) is told by its completion
/// alone, at the next tick (OBSERVED: no step before a golden-thread step's completion), a set's
/// parts at each move; a type whose card counts nothing the record holds is told nothing
/// ([`objectives::stepped`]).
pub(super) fn steps(
    book: &Activities,
    own: u64,
    adventurer: &Adventurer,
    moved: &[(String, i64)],
) -> Vec<RawMessage> {
    let one_shot = |id: &str| {
        let objective = book.get(id).map(|a| &a.objective);
        objective.is_some_and(|objective| objective.count <= 1 && objective.any.is_empty())
    };
    let count = adventurer.held.len();
    moved
        .iter()
        .filter(|(id, progress)| !(one_shot(id) && *progress >= 1))
        .filter_map(|(id, _)| {
            let held = adventurer.get(id)?;
            objectives::stepped(own, (held, definition(book, held)?), count)
        })
        .collect()
}

/// The quests the delve bosses' deaths among `events` credit: each player its controller's
/// `QuestRewardsGranted` goes to (every player of the world, `libretrv_world::delves::lair`), with
/// the controller, once.
pub(super) fn delve_quests(events: &[Outgoing]) -> Vec<(SessionId, EntityId)> {
    let mut quests = Vec::new();
    for out in events.iter().filter(|out| is_lair_rewards(out)) {
        if let WorldEvent::Delve(DelveEvent::Net { entity, .. }) = &out.event
            && !quests.contains(&(out.to, *entity))
        {
            quests.push((out.to, *entity));
        }
    }
    quests
}

/// A world quest that ended for a player: the player, the quest's name and the role of the chest
/// it left.
pub(super) type QuestEnded = (SessionId, Option<String>, Option<ChestRole>);

/// The world quests that ended among `events`, each for the player it was told to (libretrv_world's
/// `QuestCompleted`, which goes to that player alone).
pub(super) fn quests_ended(events: &[Outgoing]) -> Vec<QuestEnded> {
    let ended = events.iter().filter_map(|out| match &out.event {
        WorldEvent::QuestCompleted { name, chest, .. } => Some((out.to, name.clone(), *chest)),
        _ => None,
    });
    ended.collect()
}

/// Whether `out` is a lair's QuestRewardsGranted (D3b's `LairPart::Rewards`).
pub(super) fn is_lair_rewards(out: &Outgoing) -> bool {
    matches!(
        out.event,
        WorldEvent::Delve(DelveEvent::Net {
            part: Part::Lair(LairPart::Rewards(_)),
            ..
        })
    )
}

/// Why a request of the host's own changed nothing, or what a record's owner could not do; the
/// model's [`Refusal`]s are counted apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The player holds no record (the store could not be read at its join).
    NoRecord,
    /// It holds no such active adventure.
    NotHeld,
    /// A give-up of a thread's step, which would stall its thread: a step is held only after the
    /// one before it completes (ours; the client asks it of any state with a definition, FACT
    /// `FUN_1407252f0`).
    ThreadStep,
    /// A completion's claim the store or the catalog refused, which waits instead
    /// (`quest_ledger`).
    Unpaid,
    /// A stored record that did not read, kept aside and repaired at the join (`quest_ledger`).
    Unreadable,
}

/// Why an admin's adventure request was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum AdventureAdminRefusal {
    /// The account's player is in no world.
    #[error("the account's player is in no world")]
    NotInWorld,
    /// No such adventure.
    #[error("no adventure of that id")]
    Unknown,
    /// It holds no such active adventure.
    #[error("the player holds no such active adventure")]
    NotHeld,
    /// The model refused the grant.
    #[error("refused: {0}")]
    Refused(String),
    /// The record was not stored.
    #[error("the record was not stored")]
    Store,
}

/// The definition of `activity` of `book`: its objective's type and own fields, and whether it is
/// a hidden thread's step (data/golden_thread.yaml `hidden`).
pub(super) fn definition_of<'a>(
    book: &Activities,
    activity: &'a Activity,
) -> objectives::Definition<'a> {
    objectives::Definition {
        objective: &activity.objective,
        hidden: ThreadData::builtin().hides(book, &activity.id),
    }
}

/// The definition of `held` ([`definition_of`]); `None` when the book lacks it.
pub(super) fn definition<'a>(
    book: &'a Activities,
    held: &Held,
) -> Option<objectives::Definition<'a>> {
    Some(definition_of(book, book.get(&held.id)?))
}

impl WorldHost {
    /// The whole 0x23A of `session`'s player for its entry; `None` without a record.
    pub(super) fn objectives_shown(&self, session: SessionId) -> Option<Vec<u8>> {
        let adventurer = self.quest_record(session)?;
        let book = Arc::clone(&self.registry.content().activities);
        let held: Vec<_> = (adventurer.held.iter())
            .filter_map(|held| Some((held, definition(&book, held)?)))
            .collect();
        Some(objectives::body(adventurer, &held, &fixed_done(adventurer)))
    }

    /// The giver `subject` names in `session`'s player's world, by its entity id: a spawn of a
    /// giver's prefab in its world's entry ([`WorldHost::entry_spawn`]; its own s1.0 the offer),
    /// else a placed object or a delve's NPC of one (module docs); `None` for anything else.
    pub(super) fn giver_at(&self, session: SessionId, subject: i64) -> Option<AdventureSource> {
        let book = &self.registry.content().activities;
        let id = u64::try_from(subject).ok()?;
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        let now = self.registry.wall_ms(Instant::now());
        if let Some(spawn) = self.entry_spawn(session, id) {
            let (prefab, offer) = self.entry_offer(spawn, now)?;
            let source = book.source(&prefab).cloned().unwrap_or_default();
            return Some(AdventureSource {
                offered: offer.unwrap_or_default(),
                ..source
            });
        }
        let entity = EntityId(id);
        let object = instance
            .objects()
            .find(|object| object.entity == Some(entity));
        let path = match object {
            Some(object) => object.path.as_str(),
            None => AdventuresData::builtin().giver_of(delve_npc(instance, entity)?),
        };
        let source = book.source(path)?;
        let offered = self.giver_offer(path, source, entity, now)?;
        Some(AdventureSource {
            offered,
            ..source.clone()
        })
    }

    /// The offer the giver `entity` of the prefab `prefab`, whose source is `source`, shows at
    /// `now` ([`placed_offer`]); `None`, an empty s1.0 the client offers nothing for, while
    /// [`WorldHost::offer_on`] refuses it.
    pub(super) fn giver_offer(
        &self,
        prefab: &str,
        source: &AdventureSource,
        entity: EntityId,
        now: i64,
    ) -> Option<String> {
        let offer = placed_offer(source, entity, now)?;
        self.offer_on(prefab, offer).then(|| offer.to_owned())
    }

    /// The prefab of the entry spawn `spawn` when it is a giver, with the offer it shows at `now`:
    /// drawn from its prefab's pool as a placed giver's ([`WorldHost::giver_offer`]), the
    /// capture's own s1.0 only where the install gives the prefab no pool (module docs); `None`
    /// for a spawn that gives nothing.
    fn entry_offer(
        &self,
        spawn: &crate::protocol::messages::WorldSpawnEntity,
        now: i64,
    ) -> Option<(String, Option<String>)> {
        let id = spawn.entity_id?;
        let prefab = spawn_prefab(spawn)?;
        let book = &self.registry.content().activities;
        let source = book.source(&prefab);
        if let Some(source) = source.filter(|source| !source.pool.is_empty()) {
            let offer = self.giver_offer(&prefab, source, EntityId(id), now);
            return Some((prefab, offer));
        }
        let components = spawn_components(spawn);
        let own = components
            .iter()
            .find(|view| view.wire() == SOURCE_COMPONENT);
        let captured = own.and_then(|own| match own.get(1, 0) {
            Some(Val::Str(offered)) if !offered.is_empty() => Some(offered),
            _ => None,
        });
        if source.is_none() && captured.is_none() {
            return None;
        }
        let offer = captured.filter(|captured| self.offer_on(&prefab, captured));
        Some((prefab, offer))
    }

    /// Whether the giver of `prefab` may offer `offer` now: a yearly event's daily giver
    /// (data/adventures.yaml `events`) while the calendar has its event on; any other giver's
    /// event daily (category [`activity_category::AUTO`], the hub captures' February capybara and October
    /// 2021 puppies) never, as no event trvd runs names it (ours); any other offer always.
    fn offer_on(&self, prefab: &str, offer: &str) -> bool {
        let data = AdventuresData::builtin();
        if let Some(event) = data.event_of_giver(prefab) {
            return self.today.events.iter().any(|on| on == event);
        }
        let book = &self.registry.content().activities;
        (book.get(offer)).is_none_or(|activity| activity.category != activity_category::AUTO)
    }

    /// Tells `session`'s player, once in play, the offer each giver of its world's entry shows now
    /// (module docs): each one's 0x336 s1.0, empty while it offers nothing, over the capture's.
    pub(super) fn tell_givers(&mut self, session: SessionId) {
        let now = self.registry.wall_ms(Instant::now());
        let frame = self.entry_offers(session, now, |_| true);
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// The updates of the givers of `session`'s player's world's entry whose source `turned`
    /// says, each its 0x336 s1.0 at `now`.
    fn entry_offers(
        &self,
        session: SessionId,
        now: i64,
        turned: impl Fn(&AdventureSource) -> bool,
    ) -> Vec<RawMessage> {
        let Some(entry) = self.shown_entry(session) else {
            return Vec::new();
        };
        let book = &self.registry.content().activities;
        let givers = entry.spawn_burst().filter(|spawn| {
            let source = spawn_prefab(spawn).and_then(|prefab| book.source(&prefab).cloned());
            turned(&source.unwrap_or_default())
        });
        let offers =
            givers.filter_map(|spawn| Some((spawn.entity_id?, self.entry_offer(spawn, now)?)));
        offers
            .map(|(id, (_, offer))| {
                let component = objectives::offer_component(offer.as_deref().unwrap_or_default());
                entity_update(id, &[component])
            })
            .collect()
    }

    /// The givers' turns (module docs): at each turn of a giver's rotation, and whenever the
    /// yearly events on change, each player is told the new offer of each giver it is shown whose
    /// offer may have changed: its world's entry's, and the placed givers in the columns it holds.
    pub(super) fn follow_givers(&mut self) {
        let now = self.registry.wall_ms(Instant::now());
        let before = std::mem::replace(&mut self.givers_told.at, now);
        let events_changed = self.givers_told.events != self.today.events;
        self.givers_told.events.clone_from(&self.today.events);
        if before == 0 {
            return;
        }
        let turned = |source: &AdventureSource| {
            events_changed
                || offer_turn(source.rotation, before) != offer_turn(source.rotation, now)
        };
        let book = Arc::clone(&self.registry.content().activities);
        if !book.sources.values().any(turned) {
            return;
        }
        let mut frames: BTreeMap<SessionId, Vec<RawMessage>> = BTreeMap::new();
        for &session in self.members.keys() {
            let frame = self.entry_offers(session, now, turned);
            frames.entry(session).or_default().extend(frame);
        }
        for instance in self.registry.instances() {
            let world = instance.world().id;
            let givers = instance.objects().filter_map(|object| {
                let entity = object.entity?;
                let source = book.source(&object.path).filter(|source| turned(source))?;
                let offer = self.giver_offer(&object.path, source, entity, now);
                Some((object.cell, entity, offer))
            });
            let givers: Vec<_> = givers.collect();
            if givers.is_empty() {
                continue;
            }
            for session in self.sessions_in(world) {
                let held = givers
                    .iter()
                    .filter(|(cell, ..)| instance.has_column(session, *cell));
                let frame = held.map(|(_, entity, offer)| {
                    let component =
                        objectives::offer_component(offer.as_deref().unwrap_or_default());
                    entity_update(entity.0, &[component])
                });
                frames.entry(session).or_default().extend(frame);
            }
        }
        for (session, frame) in frames {
            if !frame.is_empty() {
                self.deliver_frame(session, frame, Delivery::Reliable);
            }
        }
    }

    /// `session`'s player's `RequestAdventure (id, giver)` (module docs): accepted, or refused with
    /// a line it sees (`quest_ledger`).
    pub(crate) fn request_adventure(
        &mut self,
        store: &mut Store,
        session: SessionId,
        id: &str,
        giver: i64,
    ) {
        let crystal = self.registry.adventure_item(session, giver);
        if crystal.as_deref() == Some(id) {
            return self.accept_crystal(store, session, id, giver);
        }
        let source = self.giver_at(session, giver);
        let offered = source.as_ref().is_some_and(|source| source.offers(id));
        let offered = offered && self.giver_on(session, giver);
        if let Err(refusal) = self.accept_adventure(store, session, id, (giver, offered)) {
            self.refuse_request(session, &refusal);
        }
    }

    /// Takes `id` for `session`'s player from the giver `source` that `offered` it or not, as a
    /// change of its record (`quest_ledger`), the accept told.
    ///
    /// # Errors
    ///
    /// The [`Refusal`] (`Unknown` for the host's own, counted); nothing changed or told then.
    pub(crate) fn accept_adventure(
        &mut self,
        store: &mut Store,
        session: SessionId,
        id: &str,
        (source, offered): (i64, bool),
    ) -> Result<(), Refusal> {
        let book = Arc::clone(&self.registry.content().activities);
        let now = self.registry.wall_ms(Instant::now());
        if self.quest_record(session).is_none() {
            self.count_refused(&Refused::NoRecord);
            return Err(Refusal::Unknown);
        }
        let Some(activity) = book.get(id) else {
            debug!("an adventure request names no adventure");
            self.count_refused(&Refusal::Unknown);
            return Err(Refusal::Unknown);
        };
        let standing = self.standing(session);
        let accepted = self.quest_change(store, session, true, |host, _| {
            let accept = |record: &mut Adventurer| {
                let standing =
                    |objective: &libretrv_content::tables::Objective| standing.of(objective);
                record.accept(&book, activity, (source, offered), now, &standing)
            };
            let (mut held, _) = host
                .with_record(session, accept)
                .unwrap_or(Err(Refusal::Unknown))?;
            // A club adventure is the club's whose world it was taken in (module club_progress).
            host.club_of_adventure(session, &mut held);
            host.with_record(session, |record| {
                if let Some(kept) = record.held.last_mut() {
                    kept.club = held.club;
                }
            });
            Ok(held)
        });
        let held = match accepted.unwrap_or(Err(Refusal::Unknown)) {
            Ok(held) => held,
            Err(refusal) => {
                debug!(?refusal, "an adventure request refused");
                self.count_refused(&refusal);
                return Err(refusal);
            }
        };
        let account = self.members.get(&session).map(|member| member.account);
        info!(account = ?account, adventure = held.id, "an adventure taken");
        self.count_act(session, "adventure_taken", 1);
        Ok(())
    }

    /// `session`'s player's YES to its adventure crystal `item`'s offer `id` (module docs): the
    /// adventure accepted, the crystal its giver, then the crystal taken; a refused accept keeps
    /// it, its refusal answered.
    fn accept_crystal(&mut self, store: &mut Store, session: SessionId, id: &str, item: i64) {
        let prefab = self.usable_prefab(session, item);
        if let Err(refusal) = self.accept_adventure(store, session, id, (item, true)) {
            return self.refuse_request(session, &refusal);
        }
        match self.registry.use_adventure_item(session, item) {
            Ok(events) => {
                self.route(events, None);
                if let Some(prefab) = prefab {
                    self.item_used(session, &prefab);
                }
            }
            Err(error) => warn!(session = %session, %error, "an accepted crystal was not taken"),
        }
    }

    /// `session`'s player's `TrackObjective (id)` (FACT, the server branch of `FUN_140726ba0`):
    /// f9 the id held uncompleted and not hidden, else "" (OBSERVED, the reject), told at once; a
    /// track that changes nothing is acknowledged by nothing (OBSERVED: the client tracks its f9
    /// again at each geode hub entry, and nothing answers), but a reject with nothing tracked
    /// before, which gets its "".
    pub(crate) fn track_objective(&mut self, store: &mut Store, session: SessionId, id: &str) {
        let book = Arc::clone(&self.registry.content().activities);
        let Some(record) = self.quest_record(session) else {
            return;
        };
        let (own, before) = (self.members[&session].entity.0, record.tracked.clone());
        let hidden = record.hidden(&book, ThreadData::builtin(), id);
        self.quest_change(store, session, true, |host, _| {
            host.with_record(session, |record| record.track(id, hidden));
        });
        let after = self
            .quest_record(session)
            .map(|record| record.tracked.clone());
        if before.is_empty() && after.as_deref() == Some("") {
            let frame = vec![objectives::tracked(own, "")];
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// `session`'s player's `RemoveObjective (id, _)`: it gives up the adventure, f6 op 3.
    pub(crate) fn remove_objective(&mut self, store: &mut Store, session: SessionId, id: &str) {
        let Some(record) = self.quest_record(session) else {
            return;
        };
        let held = record.get(id).is_some_and(|held| !held.done);
        if self.registry.content().activities.thread_of(id).is_some() {
            self.count_refused(&Refused::ThreadStep);
            return;
        }
        if !held {
            self.count_refused(&Refused::NotHeld);
            return;
        }
        self.quest_change(store, session, true, |host, _| {
            host.with_record(session, |record| record.abandon(id));
        });
    }

    /// `session`'s player's `SetHidden (id, hidden)`: its held state's base f1 is `hidden` (FACT, the
    /// authority's branch of `FUN_1407268a0`), told at once as an f6 op 2 of the base's f1
    /// (INFERRED: the official replicates the change in its next own update) and kept with the
    /// record, so its entries and its tracker hold it too.
    pub(crate) fn set_objective_hidden(
        &mut self,
        store: &mut Store,
        session: SessionId,
        id: &str,
        hidden: bool,
    ) {
        let Some(record) = self.quest_record(session) else {
            self.count_refused(&Refused::NoRecord);
            return;
        };
        if record.get(id).is_none() {
            self.count_refused(&Refused::NotHeld);
            return;
        }
        self.quest_change(store, session, true, |host, _| {
            host.with_record(session, |record| record.set_hidden(id, hidden));
        });
    }

    /// `session`'s player's client showed a tutorial popup in a step's place, the story's
    /// (`SendTutorialStoryPopupShown`) or Bomber Royale's how-to
    /// (`SendTutorialBomberRoyaleShown`): its `tutorialstory` or `bomberroyale` steps move (FACT,
    /// the authority's shared slots 30 and 29 raise those objectives' events).
    pub(crate) fn tutorial_popup_shown(&mut self, session: SessionId, story: bool) {
        let event = if story {
            Event::TutorialStoryShown
        } else {
            Event::BomberRoyaleShown
        };
        self.adventure_event(session, &event);
    }

    /// Items a claim, a purchase or a craft put in `session`'s player's bag (`wallet`,
    /// `merchants`, `golden_thread`): they move its `itemacquired` objectives as loot does
    /// (OBSERVED: the 3 dragon coins of expertise_fluxion_03's claim counted toward the next step,
    /// expertise_fluxion_04, in the completion's own frame: a completion's claim raises them in
    /// its change, which applies them after it, `quest_ledger`).
    pub(super) fn items_acquired(&mut self, session: SessionId, items: &[(String, u32)]) {
        for (item, count) in items {
            self.adventure_gained(session, item, *count, false);
        }
    }

    /// The zones `session`'s player stands in ([`zones`]).
    pub(super) fn zones_at(&self, session: SessionId) -> Vec<&'static str> {
        let biome = self.registry.biome_of(session).map(|biome| biome.name());
        let world = self.registry.world_of(session);
        zones(world.and_then(|world| self.registry.instance(world)), biome)
    }

    /// The counter `metric` of `session`'s player now; 0 without its counters.
    pub(super) fn metric_value(&self, session: SessionId, metric: i64) -> i64 {
        let member = self.members.get(&session);
        let tally = member.and_then(|member| member.tally.as_ref());
        let at = usize::try_from(metric).ok();
        tally
            .zip(at)
            .and_then(|(tally, at)| tally.values().get(at).copied())
            .unwrap_or(0)
    }

    /// The quests `quests` credit (each a player and its delve's controller, [`delve_quests`]):
    /// the controller's tier's quest moves the player's objectives at its zone level, and each it
    /// meets completes at once, in the boss death's frame after its kill's experience (module docs).
    pub(super) fn delve_quests_done(
        &mut self,
        store: &mut Store,
        quests: &[(SessionId, EntityId)],
    ) {
        for &(session, controller) in quests {
            let world = self.registry.world_of(session);
            let Some((name, zone)) = world.and_then(|world| self.delve_quest(world, controller))
            else {
                continue;
            };
            self.quest_done(store, session, Some(&name), zone);
        }
    }

    /// The world quests that ended for players (each its player, name and chest's role,
    /// [`quests_ended`]): each counted by its chest and paid its stars and tome charge (the
    /// `star_bar` module), then as a delve's: its name moves its player's objectives at its
    /// world's zone level and each it meets completes at once (OBSERVED: in the end's
    /// QuestRewardsGranted frame, `quest` steps g1023 c53 and na c6 x44, the 24-hour dungeons
    /// adventure's completions chl1031 c4 fr1752 and c1101b c4 fr1587; the stars DW c6, gap-2-9).
    pub(super) fn world_quests_done(&mut self, store: &mut Store, ended: &[QuestEnded]) {
        for (session, name, chest) in ended {
            self.count_quest(*session, *chest);
            if let Some(role) = chest {
                self.quest_reward(store, *session, *role);
            }
            // At its world's zone level (`identity`).
            let zone = self.identity_of(*session).map_or(0, |of| of.zone_level());
            self.quest_done(store, *session, name.as_deref(), zone);
        }
    }

    /// The quest `name` at the zone level `zone` ended for `session`'s player: its objectives
    /// moved, and each it meets completed at once, as one change of its record (`quest_ledger`).
    fn quest_done(&mut self, store: &mut Store, session: SessionId, name: Option<&str>, zone: i64) {
        let quest = Event::Quest { name, zone };
        self.quest_change(store, session, true, |host, _| {
            host.adventure_event(session, &quest);
        });
    }

    /// The quest the delve controller `controller` of `world` runs, with its tier's zone level: its
    /// tier's lair entry, `delve_boss_<boss>` (its 0xC0 f21; FACT the names welcome_back_delve
    /// takes).
    fn delve_quest(&mut self, world: WorldId, controller: EntityId) -> Option<(String, i64)> {
        let instance = self.registry.instance(world)?;
        let n = instance.delve_device(controller)?.0.tier;
        let plan = self.registry.delve_mut(world)?.plans_mut().made(n)?;
        Some((plan.lair_entry(), i64::from(plan.level)))
    }

    /// The 0x336 of the delve mob `view`'s spawn when its prefab gives adventures (the
    /// cannot-advance NPC): its offer drawn as a placed giver's ([`placed_offer`]), framed as an
    /// update's component for its overrides (module docs); `None` for any other.
    pub(super) fn delve_giver_offer(&self, view: &MobView) -> Option<Vec<u8>> {
        let book = &self.registry.content().activities;
        let giver = AdventuresData::builtin().giver_of(&view.kind);
        let source = book.source(giver).filter(|_| view.delve.is_some())?;
        let now = self.registry.wall_ms(Instant::now());
        let offer = self.giver_offer(giver, source, view.entity, now);
        Some(objectives::offer_component(
            offer.as_deref().unwrap_or_default(),
        ))
    }

    /// The items `session`'s player gained, as adventures see them: `prefab` with its tags, loot
    /// when `looted`.
    pub(super) fn adventure_gained(
        &mut self,
        session: SessionId,
        prefab: &str,
        count: u32,
        looted: bool,
    ) {
        let content = Arc::clone(self.registry.content());
        let tags = content
            .items
            .get(prefab)
            .map(|item| item.tags.clone())
            .unwrap_or_default();
        let event = Event::Gained {
            prefab,
            count: i64::from(count),
            tags: &tags,
            looted,
        };
        self.adventure_event(session, &event);
    }

    /// What the Geode caves and the hub's stations told since the last call, each event moving
    /// its player's objectives and counters ([`WorldHost::cave_event`]); a cave that ended is
    /// forgotten.
    fn follow_caves(&mut self) {
        let mut told = Vec::new();
        let mut read = BTreeMap::new();
        for instance in self.registry.instances() {
            let Some(cave) = instance.geode() else {
                continue;
            };
            let events = cave.events();
            let from = self.caves_read.0.get(&instance.id()).copied();
            let from = from.filter(|&at| at <= events.len()).unwrap_or(0);
            told.extend_from_slice(&events[from..]);
            read.insert(instance.id(), events.len());
        }
        self.caves_read.0 = read;
        told.extend(self.upgrades.take_events());
        for (session, event) in told {
            self.cave_event(session, &event);
        }
    }

    /// `session`'s player's Geode event `event` (module docs): its counters
    /// ([`WorldHost::count_cave`]); a cave's entry a `requestWorld` of its place, a critter it
    /// cared for dying a kill of the critter's prefab and tags (a tend's and a treasure's; a
    /// subdue tells none), a tool's use an interaction with the tool, an upgrade the nodes its item
    /// holds (data/adventures.yaml `caves`).
    fn cave_event(&mut self, session: SessionId, event: &CaveEvent) {
        self.count_cave(session, event);
        let names = &AdventuresData::builtin().caves;
        match event {
            // Its `requestWorld` is the world's (`identity`, `WorldHost::world_entered`).
            CaveEvent::Entered { .. } => {}
            CaveEvent::CritterDied { species, by, .. } => {
                let content = Arc::clone(self.registry.content());
                let prefab = names.critter(species);
                let tags = (content.prefabs.get(&prefab)).map_or(&[][..], |of| &of.tags[..]);
                self.adventure_event(
                    *by,
                    &Event::Killed {
                        prefab: &prefab,
                        tags,
                    },
                );
            }
            CaveEvent::ToolUsed { prefab } => {
                let prefab = prefab_key(prefab);
                self.adventure_event(session, &Event::Interacted { prefab: &prefab });
            }
            CaveEvent::ModuleUpgraded { module: item, .. }
            | CaveEvent::CompanionTrained { key: item, .. } => {
                let nodes = self.held_nodes(session, item);
                self.adventure_event(session, &Event::UpgradePath { nodes: &nodes });
            }
            _ => {}
        }
    }

    /// The upgrade nodes `session`'s player's items of `prefab` hold in the Geode stations' bags.
    fn held_nodes(&self, session: SessionId, prefab: &str) -> Vec<String> {
        let Some(inventory) = self.registry.inventory(session) else {
            return Vec::new();
        };
        let items = inventory.items().filter(|(kind, _, slot)| {
            stations::CONTAINERS.contains(kind) && slot.item.prefab.eq_ignore_ascii_case(prefab)
        });
        let nodes = items.flat_map(|(_, _, slot)| slot.item.data.upgrades().iter().cloned());
        nodes.collect()
    }

    /// The store thread's timer: each member's new day (f11 told), its adventures whose time
    /// ended (gone, told), and each one met, completed, as one change of its record
    /// (`quest_ledger`); the day's login crystal of each whose day it was not held.
    pub(super) fn follow_adventures(&mut self, store: &mut Store) {
        self.follow_caves();
        self.follow_event_adventures(store);
        let now = self.registry.wall_ms(Instant::now());
        let sessions: Vec<SessionId> = (self.members.keys().copied())
            .filter(|&session| {
                self.quest_record(session).is_some_and(|record| {
                    let ended = |held: &Held| !held.done && held.ends.is_some_and(|end| end <= now);
                    record.day_ends <= now || record.held.iter().any(ended)
                }) || !self.due_now(session).is_empty()
            })
            .collect();
        for session in sessions {
            self.quest_change(store, session, true, |host, store| {
                host.with_record(session, |record| {
                    record.roll_day(now);
                    record.expire(now);
                });
                for id in host.due_now(session) {
                    host.complete_one(store, session, &id);
                }
            });
        }
        let due: Vec<SessionId> = (self.members.keys().copied())
            .filter(|&session| {
                (self.quest_record(session)).is_some_and(|a| a.crystal_day != a.day_ends)
            })
            .collect();
        for session in due {
            self.login_crystal(store, session, now, true);
        }
    }

    /// Pays `session`'s player's crystal of the day at `now`, the day's first (module docs): its
    /// claim, whose crystal is used on grant at once and holds its 24-hour adventure (`bag`,
    /// [`WorldHost::hold_granted`]), as one change of its record; when `told` in one frame, 0x23A
    /// f6 op 1 (f8 op 3 for one done before), then the claim's goods and receipt, else its entry,
    /// still to come, shows them. A day whose adventure or claim the install lacks pays none, as
    /// none does with the calendar off.
    pub(super) fn login_crystal(
        &mut self,
        store: &mut Store,
        session: SessionId,
        now: i64,
        told: bool,
    ) {
        let content = Arc::clone(self.registry.content());
        let Some(day_ends) = self.quest_record(session).map(|record| record.day_ends) else {
            return;
        };
        let row = AdventuresData::builtin().login_crystal_of(day_ends - DAY_MS);
        let row = row.filter(|row| content.claims.get(&row.claim).is_some());
        let row = row.filter(|_| self.calendar.is_on());
        let row = row.filter(|row| content.activities.get(&row.adventure).is_some());
        let Some(row) = row else {
            self.with_record(session, |record| record.crystal_day = record.day_ends);
            return;
        };
        let Some((account, own)) = (self.members.get(&session)).map(|m| (m.account, m.entity.0))
        else {
            return;
        };
        self.quest_change(store, session, told, |host, store| {
            if host.with_record(session, |record| record.crystal_due(now)) != Some(true) {
                return;
            }
            let keys = std::slice::from_ref(&row.claim);
            match host.give_claim(store, account, keys, Claiming::Items, &[]) {
                Ok(gave) => {
                    // Its crystal is used at once, its adventure held: the hold, then the claim's
                    // goods and receipt, in one frame (module docs).
                    host.bag_moved(store, super::BagCause::Play);
                    let mut frame = host.quests_told(session);
                    frame.extend(gave.update);
                    frame.extend(gave.added.map(|delta| delta_update(own, &delta)));
                    if told && !frame.is_empty() {
                        host.deliver_frame(session, frame, Delivery::Reliable);
                    }
                    info!(account = %account, claim = row.claim, "the day's crystal given");
                }
                Err(error) => warn!(?error, "the day's crystal was not given"),
            }
        });
    }

    /// Holds for `session`'s player the adventure of `source`, an adventure crystal used on grant
    /// (`bag`): drawn as a giver's offer, from no giver, at once (OBSERVED: the login crystal's
    /// 0x23A f6 op 1 beside its claim's receipt, no bag add). One the install lacks holds nothing.
    pub(super) fn hold_granted(
        &mut self,
        store: &mut Store,
        session: SessionId,
        source: &libretrv_content::tables::AdventureSource,
    ) {
        let content = Arc::clone(self.registry.content());
        let drawn = source.drawn(crate::admin::roll_seed());
        let Some(activity) = drawn.and_then(|id| content.activities.get(id)) else {
            debug!(session = %session, ?drawn, "a crystal's adventure the install lacks");
            return;
        };
        let now = self.registry.wall_ms(Instant::now());
        let standing = self.standing(session);
        self.quest_change(store, session, true, |host, _| {
            let hold = |record: &mut Adventurer| {
                let standing =
                    |objective: &libretrv_content::tables::Objective| standing.of(objective);
                record.hold_granted(activity, now, &standing)
            };
            if let Some((held, _)) = host.with_record(session, hold) {
                info!(session = %session, adventure = held.id, "a crystal's adventure held");
            }
        });
    }

    /// The gates of the yearly events the calendar has on (module docs).
    pub(super) fn event_gates(&self) -> BTreeSet<String> {
        AdventuresData::builtin().gates_of(&self.today.events)
    }

    /// Whether the giver `subject` names in `session`'s player's world offers anything now: its
    /// offer is not refused ([`WorldHost::offer_on`]), a yearly event's daily giver off its event
    /// among them (module docs).
    fn giver_on(&self, session: SessionId, subject: i64) -> bool {
        (self.giver_at(session, subject)).is_some_and(|source| !source.offered.is_empty())
    }

    /// The yearly events' daily adventures as the calendar has them on (module docs): when those
    /// events change, every player's gates, each change told at once, and the hub's givers, once
    /// the hub here stands. Nothing before the calendar's day is worked out.
    pub(super) fn follow_event_adventures(&mut self, store: &mut Store) {
        let now = self.registry.wall_ms(Instant::now());
        if self.today.until <= now {
            return;
        }
        let data = AdventuresData::builtin();
        let on: Vec<String> = (self.today.events.iter())
            .filter(|key| data.events.contains_key(key.as_str()))
            .cloned()
            .collect();
        if self.events_shown.gates.as_ref() != Some(&on) {
            let gates = data.gates_of(&on);
            let sessions: Vec<SessionId> = self.members.keys().copied().collect();
            for session in sessions {
                self.show_gates(store, session, &gates, now);
            }
            self.events_shown.gates = Some(on.clone());
        }
        if self.events_shown.givers.as_ref() == Some(&on) {
            return;
        }
        let hub = self.registry.hub();
        let Some(hub) = hub.filter(|&hub| self.registry.instance(hub).is_some()) else {
            return;
        };
        let is_giver = |path: &str| data.event_of_giver(path).is_some();
        let mut events = self.registry.take_objects(store, hub, is_giver);
        let givers = (on.iter())
            .filter_map(|key| data.events.get(key))
            .flat_map(|row| &row.givers);
        for giver in givers {
            let spawned = |spawn| {
                spawn_prefab(spawn).is_some_and(|of| {
                    of.trim_start_matches("prefabs/")
                        .eq_ignore_ascii_case(&giver.prefab)
                })
            };
            if self.entry.spawn_burst().any(spawned) {
                continue;
            }
            let spec = ObjectSpec {
                path: giver.prefab.clone(),
                cell: self.on_ground(hub, giver.at),
                rotation: 0,
            };
            events.extend(self.registry.stand_object(store, hub, &spec));
        }
        self.route(events, None);
        info!(events = ?on, "the hub stands the yearly events' daily givers");
        self.events_shown.givers = Some(on);
    }

    /// `session`'s player's completions hold the event gates `gates` from `now`, as one change of
    /// its record (`quest_ledger`).
    fn show_gates(
        &mut self,
        store: &mut Store,
        session: SessionId,
        gates: &BTreeSet<String>,
        now: i64,
    ) {
        self.quest_change(store, session, true, |host, _| {
            host.with_record(session, |record| record.set_gates(gates, now));
        });
    }

    /// Completes `session`'s player's held adventure `id` now, as one change of its record
    /// (`quest_ledger`): paid, or its claim waiting; told in one frame. Whether it completed.
    pub(crate) fn complete_adventure(
        &mut self,
        store: &mut Store,
        session: SessionId,
        id: &str,
    ) -> bool {
        let done = self.quest_change(store, session, true, |host, store| {
            host.complete_one(store, session, id)
        });
        done.unwrap_or(false)
    }

    /// An admin's look at `account`'s adventures, labelled `label`: its player's live record when
    /// it is in a world, else the store's.
    pub(crate) fn adventures_report(
        &self,
        store: &mut Store,
        account: AccountId,
        label: libretrv_admin::results::AccountLabel,
    ) -> libretrv_admin::results::AdventuresReport {
        let book = Arc::clone(&self.registry.content().activities);
        let live = self.session_of_account(account);
        let live = live.and_then(|session| self.quest_record(session).cloned());
        let adventurer = match &live {
            Some(adventurer) => adventurer.clone(),
            None => self
                .read_extra::<Adventurer>(store, account, ADVENTURES_KEY)
                .unwrap_or_default(),
        };
        let held = adventurer.held.iter().map(|held| {
            let objective = book.get(&held.id).map(|activity| &activity.objective);
            libretrv_admin::results::AdventureHeld {
                id: held.id.clone(),
                category: held.category,
                kind: objective.map_or_else(String::new, |o| o.kind.clone()),
                progress: held.progress,
                count: objective.map_or(0, |o| o.count),
                ends: held.ends,
                done: held.done,
            }
        });
        libretrv_admin::results::AdventuresReport {
            account: label,
            live: live.is_some(),
            held: held.collect(),
            completed: adventurer.completed.clone().into_iter().collect(),
            tracked: adventurer.tracked.clone(),
            today: adventurer.today.clone(),
        }
    }

    /// The session of `account`'s player in a world.
    fn in_world(&self, account: AccountId) -> Result<SessionId, AdventureAdminRefusal> {
        (self.session_of_account(account))
            .filter(|session| self.registry.world_of(*session).is_some())
            .ok_or(AdventureAdminRefusal::NotInWorld)
    }

    /// An admin's `adventures.grant` of `id` to `account`'s player in a world, as its giver would,
    /// the giver's offer aside (audited).
    ///
    /// # Errors
    ///
    /// [`AdventureAdminRefusal`]; nothing changed then.
    pub(crate) fn grant_adventure(
        &mut self,
        store: &mut Store,
        actor: libretrv_store::Actor,
        account: AccountId,
        id: &str,
    ) -> Result<(), AdventureAdminRefusal> {
        let session = self.in_world(account)?;
        if self.registry.content().activities.get(id).is_none() {
            return Err(AdventureAdminRefusal::Unknown);
        }
        self.accept_adventure(store, session, id, (0, true))
            .map_err(|refusal| AdventureAdminRefusal::Refused(format!("{refusal:?}")))?;
        super::progress::audit_progress(store, actor, "adventures.grant", account, id);
        Ok(())
    }

    /// An admin's `adventures.complete` of `account`'s player's held `id`, paid as play would
    /// (audited).
    ///
    /// # Errors
    ///
    /// [`AdventureAdminRefusal`]; nothing changed then.
    pub(crate) fn finish_adventure(
        &mut self,
        store: &mut Store,
        actor: libretrv_store::Actor,
        account: AccountId,
        id: &str,
    ) -> Result<(), AdventureAdminRefusal> {
        let session = self.in_world(account)?;
        let held = (self.quest_record(session)).and_then(|record| record.get(id).cloned());
        if held.is_none_or(|held| held.done) {
            return Err(AdventureAdminRefusal::NotHeld);
        }
        if !self.complete_adventure(store, session, id) {
            return Err(AdventureAdminRefusal::Store);
        }
        super::progress::audit_progress(store, actor, "adventures.complete", account, id);
        Ok(())
    }
}
