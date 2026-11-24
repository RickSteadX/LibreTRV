//! What an instance's hit and effects cascade reads and writes: its entity ids and dice, its
//! content, the zone level and the spawn a hit reads, the world type and ground a condition reads,
//! the PvP and deaths switches, and today's holdings, its players, effects, entity stores and the
//! chests broken since the registry last dropped their loot ([`Sim::broken`]). A player is its
//! entry in the player store, keyed by session, plus its entity's stores (`entities.rs`):
//! [`Sim::add_player`] and [`Sim::take_player`] alone add and take one; [`Sim::player_of`] and
//! [`Sim::health`] read both, and [`Sim::at`], [`Sim::yaw`], [`Sim::scale_of`] and
//! [`Sim::combat_stats`] any kind.
//!
//! The cascade's methods are [`Sim`]'s, in the modules they belong to: the hits' in `hits`, the
//! effects' in [`crate::effects`], the ability entities' in [`crate::ability_entities`] and the
//! mobs' tick in `crate::instance`. Those that reach the world's blocks take them as a [`Blocks`],
//! which borrows the instance's block fields alone, so that the sim changes beside them.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use trove_content::tables::Prefab;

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

/// What the hit and effects cascade reads and writes (module docs).
pub(crate) struct Sim {
    /// The registry's entity ids.
    pub(crate) ids: EntityIds,
    /// The dice of the engine's hits, an effect's, a bullet's and an explosion's, and of the
    /// finder's random sort (ours: one per instance, seeded as the registry's; [`crate::combat`]).
    pub(crate) dice: Dice,
    /// The world's content.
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
    /// Its players, in session order: the player store (module docs).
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
    /// The pole explosions' asks, which the fishing takes up at its tick
    /// ([`crate::fishing::Lure`]).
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
            pickups: Vec::new(),
            converting: Vec::new(),
            wearing: Vec::new(),
            zone_born: Vec::new(),
            leaving: Vec::new(),
            health_due: Vec::new(),
            broken_pinatas: Vec::new(),
            thrown_pinatas: Vec::new(),
            mob_deaths: Vec::new(),
            soaks: Vec::new(),
            lures: Vec::new(),
            catches: Vec::new(),
            pools: BTreeMap::new(),
            fuel: crate::fuel::Fuel::default(),
            walks,
            taken: BTreeMap::new(),
            quiet_slots: false,
        }
    }

    /// The zone of the adventure ground at `at`; `None` off one.
    pub(crate) fn zone_at(&self, at: [f32; 3]) -> Option<&ZoneRecipe> {
        let ground = self.ground.as_deref()?;
        #[allow(clippy::cast_possible_truncation)] // a block column
        let zone = ground.zone_at(at[0].floor() as i32, at[2].floor() as i32)?;
        ground.recipe().zones.get(zone)
    }

    /// Where a player at `at` comes back after a knockout or a death: in a run's world the arrival
    /// of the room it is in ([`crate::pads::RoomRun::arrival`]), else the world's spawn.
    pub(crate) fn comeback(&self, at: Position) -> Position {
        let room = self.pads.as_ref().and_then(|pads| pads.run_at(at.x));
        room.map_or(self.spawn, |room| {
            let [x, y, z] = room.arrival;
            Position::new(x, y, z)
        })
    }

    /// Whether `at` lies in a run's Pinnacle, whose dead the server raises ([`crate::skulls`]).
    pub(crate) fn in_pinnacle(&self, at: Position) -> bool {
        let room = self.pads.as_ref().and_then(|pads| pads.run_at(at.x));
        room.is_some_and(|room| room.skulls.is_pinnacle())
    }

    /// The players in play ([`Player::in_play`]) within `reach` blocks of `at`, nearest first
    /// (progression design-v2 2.1): who is near a drop, a chest's or a pickup's or a piñata's.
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

    /// Who gets the loot that falls at `at` from what `first`'s player broke or killed
    /// (progression design-v2 2.1): `first` wherever it stands, then the players near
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

    /// `event` to every player present.
    pub(crate) fn to_all(&self, event: &WorldEvent) -> Vec<Outgoing> {
        self.players
            .keys()
            .map(|&to| Outgoing::new(to, event.clone()))
            .collect()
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
    }

    /// Takes the player of `session` away (rule 4 of `entities.rs`), telling nobody: the player
    /// store's entry, `None` for one not here. Its leave tells the rest.
    pub(crate) fn take_player(&mut self, session: SessionId) -> Option<Player> {
        let player = self.players.remove(&session)?;
        self.ents.despawn(player.entity);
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

    /// The prefab `id` was born of, if any.
    pub(crate) fn prefab_of(&self, id: EntityId) -> Option<&Prefab> {
        let spawned = self.ents.spawned.get(&id)?;
        self.content.prefabs.get(&spawned.prefab)
    }

    /// `reach` placed on the attacker `id`, at the scale it is drawn at ([`MeleeReach::scaled`]).
    pub(crate) fn placed(&self, id: EntityId, reach: MeleeReach) -> MeleeReach {
        reach.scaled(self.scale_of(id))
    }

    /// Which way `id` faces, when it does.
    pub(crate) fn yaw(&self, id: EntityId) -> Option<f32> {
        if let Some((_, player)) = self.player_of(id) {
            return Some(player.rotation.yaw);
        }
        if let Some(mind) = self.ents.brain.get(&id) {
            return Some(mind.ai.yaw());
        }
        self.ents.place.get(&id).and_then(|place| place.yaw)
    }

    /// The stats of `id`, which it hits with and is hit by: a player's sheet, a mob's with its
    /// sheet's PhysicalDamage, SpellDamage, IncomingDamageMod (Shadow Titans steps S3a, S2b and
    /// WP1) and OutgoingDamageMod (knight step KN1), a minion's so too (the Tomb Raiser's step
    /// TR7), a fuse's; another ability entity hands on none. A dealer's hit adds its class bonus
    /// ([`Sim::class_bonus`]).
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

    /// The health of `session`'s player: its vitals and its regeneration clock.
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

    /// Takes the mob `id` away at `now` (rule 4 of `entities.rs`), telling nobody: where it was,
    /// `None` for one the instance does not keep. Each caller tells of the removal in its own
    /// order, and the mob's effects go silently at the next effects tick ([`crate::effects`]).
    pub(crate) fn remove_mob(&mut self, id: EntityId, now: Instant) -> Option<[f32; 3]> {
        let position = self.ents.brain.get(&id)?.ai.position(now);
        self.ents.despawn(id);
        self.unmark(Marked::Mob(id));
        Some(position)
    }

    /// Takes the mobs `mobs` away at `now` as a `!despawn` does, with the mobs they own (0x0C f0),
    /// theirs too, and first what all of them cast, so nothing in flight lands later: no death
    /// and no kill, every player present told of each removal (step T7: a room's wipe and a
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
