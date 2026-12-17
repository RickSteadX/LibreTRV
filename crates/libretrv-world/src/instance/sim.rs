//! What an instance's hit and effects cascade reads and writes ([`Sim`]).
//!
//! A player is its entry in the player store, keyed by session, plus its entity's stores
//! (`entities.rs`); only [`Sim::add_player`] and [`Sim::take_player`] add or take one. The
//! cascade's methods live in the modules they belong to (`hits`, [`crate::effects`],
//! [`crate::ability_entities`], `crate::instance`). Those that reach the world's blocks take a
//! [`Blocks`], which borrows only the instance's block fields so the sim can change beside them.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::Prefab;

use super::{Broken, Health, Instance, Player, Vitals};
use crate::abilities::Release;
use crate::class::ClassId;
use crate::combat::{
    CombatStats, Dice, INCOMING_DAMAGE, MeleeReach, OUTGOING_DAMAGE, PHYSICAL_DAMAGE, SPELL_DAMAGE,
};
use crate::content::WorldContent;
use crate::effects::{EffectStore, Pickup};
use crate::entities::{Birth, Entities, Marked};
use crate::events::{EntityId, EntityIds, Outgoing, SessionId, WorldEvent};
use crate::geom::Position;
use crate::motion::Blocks;
use crate::stats::STAT_COUNT;
use crate::terrain::TerrainGenerator;
use crate::wear::BlockWear;
use crate::worlds::ZoneRecipe;

/// What the hit and effects cascade reads and writes.
pub(crate) struct Sim {
    /// The registry's entity ids.
    pub(crate) ids: EntityIds,
    /// The dice of the engine's hits, an effect's, a bullet's and an explosion's, and of the
    /// finder's random sort (ours: one per instance, seeded as the registry's; [`crate::combat`]).
    pub(crate) dice: Dice,
    pub(crate) content: Arc<WorldContent>,
    /// The world's zone level, its adventure ground's tier (0 off one): its spawns' level and its
    /// clears' experience's; a kill's reads where it fell (a Shadow Tower room's floor's).
    pub(crate) level: u32,
    /// The world's type in the exe's table (`converters::world_type`), which a `WorldType`
    /// condition reads.
    pub(crate) world_type: i64,
    /// The adventure ground the world stands on, whose zones a `ZoneTag` condition reads
    /// ([`Sim::zone_at`]).
    pub(crate) ground: Option<Arc<crate::AdventureGround>>,
    /// Where players appear, which a knockout sends them to.
    pub(crate) spawn: Position,
    /// A run's rooms, whose arrivals a knockout and a respawn go to ([`Sim::comeback`]) and whose
    /// class bonus its players' hits take ([`Sim::class_bonus`]): the generator's
    /// ([`Instance::pads`]), kept at the world's birth, as a run's world is never generated anew.
    pub(crate) pads: Option<Arc<crate::pads::Pads>>,
    /// The world's PvP switch, the copy every hit decision reads, the strike's and the cascade's;
    /// [`Instance::set_pvp`] sets it with the world's stored record.
    pub(crate) pvp: bool,
    /// Whether a hit that takes a player to 0 kills it, else knocks it out: the registry's switch
    /// ([`crate::Registry::set_player_death`]), which it sets on every instance it holds and on
    /// each it opens ([`Instance::set_deaths`]), for every hit on a player.
    pub(crate) deaths: bool,
    /// The client's number of each class, which a 0x210's class check reads
    /// ([`Sim::class_number`]): the registry's ([`crate::Registry::set_class_blocks`]), which it
    /// sets on every instance it holds and on each it opens.
    pub(crate) class_numbers: BTreeMap<ClassId, usize>,
    /// The player store, in session order.
    pub(crate) players: BTreeMap<SessionId, Player>,
    /// The effects its players, mobs and ability entities hold ([`crate::effects`]).
    pub(crate) effects: EffectStore,
    /// Its entities' component stores (`entities.rs`): its bullets and the ability entities in
    /// it ([`crate::ability_entities`]), its mobs, the dead ones not yet gone among them
    /// ([`crate::mobs`]), its players' entities and their allies ([`crate::allies`]).
    pub(crate) ents: Entities,
    /// The damaged blocks, which the block tool and a projectile's block contacts wear
    /// ([`crate::wear`]).
    pub(crate) wear: BlockWear,
    /// The dungeon chests broken, whose loot waits for the registry's dice
    /// (`Instance::take_broken`).
    pub(crate) broken: Vec<Broken>,
    /// The Cursed Skulls a player's hit struck, which start once the hit's source is done
    /// (`Instance::skulls_struck`).
    pub(crate) struck_totems: Vec<EntityId>,
    /// The players' hits on delve devices, which wait for their hook
    /// (`crate::delves::hooks::tick`).
    pub(crate) device_hits: Vec<super::hits::DeviceHit>,
    /// The players who died, and where, which wait for the delve hook
    /// (`crate::delves::hooks::tick`).
    pub(crate) player_deaths: Vec<(SessionId, [f32; 3])>,
    /// A delve's world's modifier state the engine keeps: its summons waiting for their births
    /// and its chasing mobs (`crate::delves::mods`); `None` in any other world.
    pub(crate) delve_mods: Option<Box<crate::delves::mods::SimMods>>,
    /// The cubes of the drops ([`crate::effects`]), from their birth to their going.
    pub(crate) pickups: Vec<Pickup>,
    /// The block converters' acts the effects queued for the tick ([`crate::converters`]).
    pub(crate) converting: Vec<crate::converters::Conversion>,
    /// The shaped hits' block parts the effects queued for the tick (`Sim::tick_wearing`).
    pub(crate) wearing: Vec<crate::effects::Wearing>,
    /// The mobs zone spawns bore since the last tick, whose activations the instance queues.
    pub(crate) zone_born: Vec<EntityId>,
    /// The dead Titans whose live summons leave, each with when (`Sim::summons_leave`).
    pub(crate) leaving: Vec<(Instant, EntityId)>,
    /// The mobs whose health their zone spawn's effects changed at their births, each with when
    /// it is told (`Sim::mob_born`).
    pub(crate) health_due: Vec<(Instant, EntityId)>,
    /// The modded mobs a hit took from, or was dealt by, since the last tick, each with the
    /// other and whether it dealt it (`Sim::tick_affixes`).
    pub(crate) affix_struck: Vec<(EntityId, EntityId, bool)>,
    /// The piñatas broken, where they fell, whose loot waits for the registry's dice
    /// ([`crate::lootbox`]).
    pub(crate) broken_pinatas: Vec<(crate::lootbox::Pinata, [f32; 3])>,
    /// The throwers of the piñatas born, for the registry's acts ([`crate::Act::PinataThrown`]).
    pub(crate) thrown_pinatas: Vec<SessionId>,
    /// The mobs dead since the registry last settled them, each one's kill and loot waiting
    /// (`Registry::settle_deaths`).
    pub(crate) mob_deaths: Vec<super::MobDeath>,
    /// The thrown sponges' asks, which the instance takes up after its tick ([`super::Soak`]).
    pub(crate) soaks: Vec<super::Soak>,
    /// The town portals' spawns born since the last tick, whose portals open at the next
    /// ([`crate::town_portal`]).
    pub(crate) town_portals: Vec<crate::town_portal::PortalDue>,
    /// The pole explosions' asks, which the fishing takes up at its tick
    /// ([`crate::fishing::Lure`]).
    /// The net explosions' asks since the last tick ([`crate::nets`]).
    pub(crate) nets: Vec<crate::nets::NetAsk>,
    pub(crate) lures: Vec<crate::fishing::Lure>,
    /// The reels that landed a catch, which the registry draws and drops
    /// ([`crate::fishing::Landed`]).
    pub(crate) catches: Vec<crate::fishing::Landed>,
    /// The catches each fished pool cell holds before it empties, drawn at its first; never saved
    /// ([`crate::fishing::PoolLeft`]).
    pub(crate) pools: BTreeMap<crate::geom::BlockPos, crate::fishing::PoolLeft>,
    /// Its holders' fuel pools ([`crate::fuel`]).
    pub(crate) fuel: crate::fuel::Fuel,
    /// The A* pops its brains' walks take a tick ([`crate::walks::Budget`]).
    pub(crate) walks: crate::walks::Budget,
    /// Each brain's answer of whether it may take a target, till when it holds
    /// (`Sim::valid_target`).
    pub(crate) taken: BTreeMap<(EntityId, EntityId), (Instant, bool)>,
    /// While set, a slot cooldown 0x322 that goes on starts nothing: a respawn's re-wear
    /// (`Instance::put_on_worn`).
    pub(crate) quiet_slots: bool,
    /// Which mobs each player is shown (`super::sight`).
    pub(crate) sights: super::sight::Sights,
    /// A Bonus XP week's +100 % experience ([`crate::Bonuses::bonus_xp`]).
    pub(crate) bonus_xp: bool,
    /// A PvP match's sides, by player entity ([`crate::Registry::set_side`]): one team's players do
    /// not hurt each other ([`Sim::rivals`]), and each comes back at its side's spawns.
    pub(crate) sides: BTreeMap<EntityId, crate::minigame::Side>,
}

impl Sim {
    /// An empty sim of a world of the type `world_type` and `content` on `generator`'s terrain,
    /// its PvP switch `pvp`, its ids from `ids`, the registry's.
    pub(super) fn new(
        content: Arc<WorldContent>,
        ids: EntityIds,
        generator: &dyn TerrainGenerator,
        pvp: bool,
        world_type: i64,
    ) -> Self {
        let ground = super::ground_of(generator).cloned();
        let level = (ground.as_ref()).map_or(0, |ground| u32::from(ground.world().tier.get()));
        let wear = BlockWear::new(content.data.tuning().wear.max_worn_blocks);
        let walks = crate::walks::Budget::new(content.data.tuning().walks.pops_per_tick);
        let sights = super::sight::Sights::new(&content.data.tuning().world);
        Self {
            ids,
            dice: Dice::default(),
            content,
            level,
            world_type,
            ground,
            spawn: generator.spawn(),
            pads: super::pads_of(generator).cloned(),
            pvp,
            deaths: true,
            class_numbers: BTreeMap::new(),
            players: BTreeMap::new(),
            effects: EffectStore::new(),
            ents: Entities::default(),
            wear,
            broken: Vec::new(),
            struck_totems: Vec::new(),
            device_hits: Vec::new(),
            player_deaths: Vec::new(),
            delve_mods: None,
            pickups: Vec::new(),
            converting: Vec::new(),
            wearing: Vec::new(),
            zone_born: Vec::new(),
            leaving: Vec::new(),
            health_due: Vec::new(),
            affix_struck: Vec::new(),
            broken_pinatas: Vec::new(),
            thrown_pinatas: Vec::new(),
            mob_deaths: Vec::new(),
            soaks: Vec::new(),
            lures: Vec::new(),
            nets: Vec::new(),
            town_portals: Vec::new(),
            catches: Vec::new(),
            pools: BTreeMap::new(),
            fuel: crate::fuel::Fuel::default(),
            walks,
            taken: BTreeMap::new(),
            quiet_slots: false,
            sights,
            bonus_xp: false,
            sides: BTreeMap::new(),
        }
    }

    /// The zone of the adventure ground at `at`; `None` off one.
    pub(crate) fn zone_at(&self, at: [f32; 3]) -> Option<&ZoneRecipe> {
        self.zone_recipe(self.zone_index_at(at)?)
    }

    /// The recipe's index of the zone of the adventure ground at `at`; `None` off one.
    pub(crate) fn zone_index_at(&self, at: [f32; 3]) -> Option<usize> {
        let ground = self.ground.as_deref()?;
        ground.zone_at(at[0].floor() as i32, at[2].floor() as i32)
    }

    /// The adventure ground's zone of the recipe's index `zone`.
    pub(crate) fn zone_recipe(&self, zone: usize) -> Option<&ZoneRecipe> {
        self.ground.as_deref()?.recipe().zones.get(zone)
    }

    /// Where the player `player` at `at` comes back after a knockout or a death: in a PvP match
    /// the spawn of its side farthest from `at` ([`crate::minigame::farthest`]), in a run's world
    /// the arrival of the room it is in ([`crate::pads::RoomRun::arrival`]), in an adventure2
    /// world its own arrival (`Player::arrival`), else the world's spawn.
    pub(crate) fn comeback(&self, player: EntityId, at: Position) -> Position {
        let side = self.sides.get(&player);
        let spawns = side.map_or(&[][..], |side| &side.spawns[..]);
        if let Some([x, y, z]) = crate::minigame::farthest(spawns, at.to_array()) {
            return Position::new(x, y, z);
        }
        let session = self.ents.session.get(&player);
        if let Some(own) = session.and_then(|session| self.players.get(session)?.arrival) {
            return own;
        }
        let room = self.pads.as_ref().and_then(|pads| pads.run_at(at.x));
        room.map_or(self.spawn, |room| {
            let [x, y, z] = room.arrival;
            Position::new(x, y, z)
        })
    }

    /// Whether a hit of the player entity `from` may hurt the player entity `to`: in a PvP world,
    /// unless a match put both on one team ([`Sim::sides`]).
    pub(crate) fn rivals(&self, from: EntityId, to: EntityId) -> bool {
        let team = |player: EntityId| self.sides.get(&player).map(|side| side.team);
        self.pvp && (team(from).is_none() || team(from) != team(to))
    }

    /// Whether `at` lies in a run's Pinnacle, whose dead the server raises ([`crate::skulls`]).
    pub(crate) fn in_pinnacle(&self, at: Position) -> bool {
        let room = self.pads.as_ref().and_then(|pads| pads.run_at(at.x));
        room.is_some_and(|room| room.skulls.is_pinnacle())
    }

    /// The players in play ([`Player::in_play`]) within `reach` blocks of `at`, nearest first:
    /// who is near a drop, a chest's or a pickup's or a piñata's.
    pub(crate) fn players_near(&self, at: Position, reach: f32) -> Vec<SessionId> {
        let reach = f64::from(reach);
        let mut near: Vec<(f64, SessionId)> = (self.players.iter())
            .filter(|(_, player)| player.in_play())
            .map(|(&session, player)| (player.position.distance_squared(at), session))
            .filter(|&(distance, _)| distance <= reach * reach)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.into_iter().map(|(_, session)| session).collect()
    }

    /// Who gets the loot that falls at `at` from what `first`'s player broke or killed:
    /// `first` wherever it stands, then the players near
    /// ([`Sim::players_near`] within `reach`) that `keep` takes; `most` at most.
    pub(crate) fn looters(
        &self,
        first: Option<SessionId>,
        at: [f32; 3],
        (reach, most): (f32, usize),
        keep: impl Fn(&SessionId) -> bool,
    ) -> Vec<SessionId> {
        let near = self.players_near(Position::new(at[0], at[1], at[2]), reach);
        let others = near
            .into_iter()
            .filter(|session| Some(*session) != first && keep(session));
        first.into_iter().chain(others).take(most).collect()
    }

    /// `event` to every player present, but an event about a mob to those shown it, and one about
    /// what a mob's chain cast to those told of its birth (`super::sight`).
    pub(crate) fn to_all(&self, event: &WorldEvent) -> Vec<Outgoing> {
        use super::sight::Audience;
        let players = self.players.keys().copied();
        let audience = self.audience(event);
        let told = |to: &SessionId| match audience {
            Audience::All => true,
            Audience::Seers(mob) => self.sights.sees(*to, mob),
            Audience::Told(told) => told.contains(to),
            Audience::Owner(owner) => *to == owner,
        };
        players
            .filter(told)
            .map(|to| Outgoing::new(to, event.clone()))
            .collect()
    }

    /// Each of `events` as [`Sim::to_all`] sends it, in order.
    pub(crate) fn to_all_each(&self, events: &[WorldEvent]) -> Vec<Outgoing> {
        events.iter().flat_map(|event| self.to_all(event)).collect()
    }

    /// Adds `player` of `session` with `vitals`: its entity's birth ([`Birth::Player`]) and its
    /// place in the player store, telling nobody. The join is its one caller.
    pub(crate) fn add_player(&mut self, session: SessionId, player: Player, vitals: Vitals) {
        let id = player.entity;
        // Every mob and player holds vitals and every ability entity, prop and ally a place, from
        // birth to despawn.
        debug_assert!(
            !self.ents.vitals.contains_key(&id) && !self.ents.place.contains_key(&id),
            "{id} is taken"
        );
        debug_assert_eq!(vitals.alive(), player.death.is_none(), "two alive bits");
        self.ents.spawn(id, Birth::Player { session, vitals });
        self.players.insert(session, player);
        self.sights.forget(session);
    }

    /// Takes the player of `session` away (rule 4 of `entities.rs`), telling nobody: the player
    /// store's entry, `None` for one not here. Its leave tells the rest.
    pub(crate) fn take_player(&mut self, session: SessionId) -> Option<Player> {
        let player = self.players.remove(&session)?;
        self.ents.despawn(player.entity);
        self.sights.forget(session);
        Some(player)
    }

    /// The player whose entity is `id`, and its session ([`Entities`]'s index).
    pub(crate) fn player_of(&self, id: EntityId) -> Option<(SessionId, &Player)> {
        let session = *self.ents.session.get(&id)?;
        self.players.get(&session).map(|player| (session, player))
    }

    /// The client's number of the class of the player whose entity is `id`; `None` for no player
    /// or a class [`Sim::class_numbers`] does not number, such as an `_ultimate` variant.
    pub(crate) fn class_number(&self, id: EntityId) -> Option<i64> {
        let class = self.player_of(id)?.1.class;
        let number = self.class_numbers.get(&class)?;
        i64::try_from(*number).ok()
    }

    /// Where `id`, a player, a mob, an ability entity, a prop or an ally of the instance, stands at
    /// `now`.
    pub(crate) fn at(&self, id: EntityId, now: Instant) -> Option<[f32; 3]> {
        if let Some((_, player)) = self.player_of(id) {
            return Some(player.position.to_array());
        }
        if let Some(mind) = self.ents.brain.get(&id) {
            return Some(mind.ai.position(now));
        }
        let place = self.ents.place.get(&id)?;
        let ally = self.ents.ally.get(&id);
        Some(ally.map_or(place.at, |follow| follow.at(place.at, now)))
    }

    /// The scale `id` is drawn at, 0x2E f4, which a summon hands on: a player's from tuning.yaml
    /// ([`crate::data::Data::player_scale`]), a minion's or a mob's its prefab's, each times its
    /// scales' factor ([`crate::effects`]), 1 for any other (ours).
    pub(crate) fn scale_of(&self, id: EntityId) -> f32 {
        if self.player_of(id).is_some() {
            return self.content.data.player_scale() * self.size_factor(id);
        }
        if !self.ents.minion.contains_key(&id) && !self.ents.brain.contains_key(&id) {
            return 1.0;
        }
        let prefab = self.prefab_of(id);
        prefab.and_then(|prefab| prefab.scale).unwrap_or(1.0) * self.size_factor(id)
    }

    pub(crate) fn prefab_of(&self, id: EntityId) -> Option<&Prefab> {
        let spawned = self.ents.spawned.get(&id)?;
        self.content.prefabs.get(&spawned.prefab)
    }

    /// `reach` placed on the attacker `id`, at the scale it is drawn at ([`MeleeReach::scaled`]).
    pub(crate) fn placed(&self, id: EntityId, reach: MeleeReach) -> MeleeReach {
        reach.scaled(self.scale_of(id))
    }

    pub(crate) fn yaw(&self, id: EntityId) -> Option<f32> {
        if let Some((_, player)) = self.player_of(id) {
            return Some(player.rotation.yaw);
        }
        if let Some(mind) = self.ents.brain.get(&id) {
            return Some(mind.ai.yaw());
        }
        self.ents.place.get(&id).and_then(|place| place.yaw)
    }

    /// The stats `id` hits with and is hit by: a player's sheet; a mob's, a minion's or a fuse's
    /// with its sheet's damage stats and mods; none for another ability entity. A dealer's hit
    /// adds its class bonus ([`Sim::class_bonus`]).
    pub(crate) fn combat_stats(&self, id: EntityId) -> Option<CombatStats> {
        if let Some((_, player)) = self.player_of(id) {
            return Some(CombatStats::of(&player.stats));
        }
        let lives = self.ents.vitals.contains_key(&id);
        let stats = self.ents.stats.get(&id).copied().filter(|_| lives)?;
        let sheet = match (self.ents.brain.get(&id), self.ents.minion.get(&id)) {
            (Some(mind), _) => &mind.sheet,
            (None, Some(minion)) => &minion.sheet,
            (None, None) => return Some(stats),
        };
        let mut values: [f32; STAT_COUNT] = std::array::from_fn(|stat| stats.stat(stat));
        for stat in [
            PHYSICAL_DAMAGE,
            SPELL_DAMAGE,
            INCOMING_DAMAGE,
            OUTGOING_DAMAGE,
        ] {
            values[stat] = sheet.value(stat, values[stat]);
        }
        Some(CombatStats::from_values(values))
    }

    /// The factor on the damage a player of `class` deals: in a floor's run its class bonus by how
    /// many players present have that class ([`crate::pads::Pads::class_bonus`]), else 1. A
    /// minion's or an ability entity's hit takes its chain's player's.
    pub(crate) fn class_bonus(&self, class: ClassId) -> f32 {
        let players = self.players.values();
        let sharing = players.filter(|player| player.class == class).count();
        self.pads
            .as_ref()
            .map_or(1.0, |pads| pads.class_bonus(sharing))
    }

    /// The vitals and regeneration clock of `session`'s player.
    pub(crate) fn health(&self, session: SessionId) -> Option<Health> {
        let player = self.players.get(&session)?;
        let vitals = self.ents.vitals.get(&player.entity)?;
        Some(Health {
            now: vitals.now(),
            max: vitals.max,
            regen_at: player.regen_at,
        })
    }

    /// The most health of `session`'s player follows stat 2 of its sheet, its health within it
    /// ([`Vitals::follow`]): a restat's and an effect's mods'.
    pub(crate) fn follow_max_health(&mut self, session: SessionId) {
        let Some(player) = self.players.get(&session) else {
            return;
        };
        if let Some(vitals) = self.ents.vitals.get_mut(&player.entity) {
            vitals.follow(player.stats.max_health());
        }
    }

    /// The most health of `session`'s player follows stat 2 of its sheet, a rise raising its
    /// health by as much ([`Vitals::grow`]): a `SetStatRescaler`'s (ours).
    pub(crate) fn grow_max_health(&mut self, session: SessionId) {
        let Some(player) = self.players.get(&session) else {
            return;
        };
        if let Some(vitals) = self.ents.vitals.get_mut(&player.entity) {
            vitals.grow(player.stats.max_health());
        }
    }

    /// Takes the mob `id` away at `now` (rule 4 of `entities.rs`), telling nobody: where it was,
    /// `None` for one the instance does not keep. Each caller tells of the removal in its own
    /// order, and the mob's effects go silently at the next effects tick ([`crate::effects`]).
    pub(crate) fn remove_mob(&mut self, id: EntityId, now: Instant) -> Option<[f32; 3]> {
        let position = self.ents.brain.get(&id)?.ai.position(now);
        self.ents.despawn(id);
        self.unmark(Marked::Mob(id));
        self.sights.removed(id);
        Some(position)
    }

    /// Takes the mobs `mobs` away at `now` as a `!despawn` does, with the mobs they own (0x0C f0),
    /// theirs too, and first what all of them cast, so nothing in flight lands later: no death
    /// and no kill, every player present told of each removal (a room's wipe and a
    /// dead Titan's live summons, one removal per entity).
    pub(crate) fn take_away(&mut self, mobs: Vec<EntityId>, now: Instant) -> Vec<Outgoing> {
        let mobs = self.and_owned(mobs);
        let mut events = Vec::new();
        for &mob in &mobs {
            events.extend(self.drop_ability_entities_of(mob));
        }
        events.extend(self.removed(mobs, now));
        events
    }

    /// [`Sim::take_away`], but what the mobs cast lives out its time, dealing nothing once its
    /// caster is gone (a Pinnacle's wipe, [`crate::skulls`]).
    pub(crate) fn take_away_leaving_casts(
        &mut self,
        mobs: Vec<EntityId>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let mobs = self.and_owned(mobs);
        self.removed(mobs, now)
    }

    /// `mobs` with the mobs they own (0x0C f0), theirs too.
    fn and_owned(&self, mut mobs: Vec<EntityId>) -> Vec<EntityId> {
        let mut looked = 0;
        while let Some(&owner) = mobs.get(looked) {
            let minds = self.ents.brain.iter();
            let owned =
                minds.filter(|(mob, mind)| mind.view.owner == Some(owner) && !mobs.contains(mob));
            let owned: Vec<EntityId> = owned.map(|(&mob, _)| mob).collect();
            mobs.extend(owned);
            looked += 1;
        }
        mobs
    }

    /// Removes `mobs` at `now`, every player present told of each removal.
    fn removed(&mut self, mobs: Vec<EntityId>, now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for mob in mobs {
            if let Some(position) = self.remove_mob(mob, now) {
                events.extend(self.to_all(&WorldEvent::MobRemoved { mob, position }));
            }
        }
        events
    }

    /// A stationary target at `at` that goes with `with`, told to no one
    /// ([`crate::ability_entities::finder`]).
    pub(crate) fn mark(&mut self, at: [f32; 3], with: Marked) {
        let id = self.ids.next();
        self.ents.spawn(id, Birth::Marker { at, with });
    }

    /// Takes the stationary targets that go with `with` away, telling no one.
    pub(crate) fn unmark(&mut self, with: Marked) {
        let marked = self.ents.marker.iter().filter(|(_, goes)| **goes == with);
        for id in marked.map(|(&id, _)| id).collect::<Vec<_>>() {
            self.ents.despawn(id);
        }
    }

    /// Takes the dungeon prop `id` away (rule 4 of `entities.rs`), telling nobody: where it stood,
    /// `None` for one the instance does not keep. Each caller tells of the removal.
    pub(crate) fn remove_prop(&mut self, id: EntityId) -> Option<[f32; 3]> {
        if !self.ents.prop.contains_key(&id) {
            return None;
        }
        let at = self.ents.place.get(&id)?.at;
        self.ents.despawn(id);
        Some(at)
    }
}

impl Instance {
    /// The sim, with the world's blocks borrowed beside it ([`Blocks::new`]).
    pub(crate) fn sim_and_blocks(&mut self) -> (&mut Sim, Blocks<'_>) {
        let blocks = Blocks::new(
            &self.config.bounds,
            &*self.generator,
            (&self.edits, &self.plots, &self.transient, &self.flow.layer),
            &self.anchors,
            (&self.content.blocks, self.content.data.liquids()),
            self.is_open(),
        );
        (&mut self.sim, blocks)
    }

    /// [`Sim::fire`] over the world's blocks.
    pub(crate) fn fire(&mut self, fire: crate::abilities::Fire, now: Instant) -> Vec<Outgoing> {
        let (sim, blocks) = self.sim_and_blocks();
        sim.fire(&blocks, fire, now)
    }

    /// [`Sim::fire_volley`] over the world's blocks.
    pub(crate) fn fire_volley(
        &mut self,
        volley: Vec<crate::abilities::Fire>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (sim, blocks) = self.sim_and_blocks();
        sim.fire_volley(&blocks, volley, now)
    }

    /// [`Sim::summon`] over the world's blocks.
    pub(crate) fn summon(&mut self, release: Release, now: Instant) -> Vec<Outgoing> {
        let (sim, blocks) = self.sim_and_blocks();
        sim.summon(&blocks, release, now)
    }

    /// [`Sim::dash`] over the world's blocks.
    pub(crate) fn dash(
        &mut self,
        owner: EntityId,
        path: &str,
        way: ([f32; 3], [f32; 3]),
        now: Instant,
    ) -> Vec<Outgoing> {
        let (sim, blocks) = self.sim_and_blocks();
        sim.dash(&blocks, owner, path, way, now)
    }

    /// [`Sim::blink`] over the world's blocks.
    pub(crate) fn blink(
        &mut self,
        owner: EntityId,
        path: &str,
        direction: [f32; 3],
        now: Instant,
    ) -> (Vec<Outgoing>, Option<[f32; 3]>) {
        let (sim, blocks) = self.sim_and_blocks();
        sim.blink(&blocks, owner, path, direction, now)
    }

    /// [`Sim::run_spawns`] over the world's blocks.
    pub(crate) fn run_spawns(
        &mut self,
        spawns: Vec<crate::effects::SpawnRequest>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (sim, blocks) = self.sim_and_blocks();
        sim.run_spawns(&blocks, spawns, now)
    }

    /// Applies the effect `prefab` to `holder` as [`Sim::apply`] does at `now`, then runs the
    /// spawns it asked for ([`Sim::run_spawns`]): what the players are told of both.
    pub(crate) fn apply_effect(
        &mut self,
        who: (EntityId, EntityId, Option<i64>),
        prefab: &str,
        via: crate::effects::Via,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (sim, blocks) = self.sim_and_blocks();
        let application = sim.apply(who, prefab, via, now);
        let mut events = application.events;
        events.extend(sim.run_spawns(&blocks, application.spawns, now));
        events
    }

    /// [`Sim::end_item_effects`].
    pub(crate) fn end_item_effects(&mut self, holder: EntityId, items: &[i64]) -> Vec<Outgoing> {
        self.sim.end_item_effects(holder, items)
    }
}
