//! What an instance's hit and effects cascade reads and writes (docs/ecs-plan.md step E5): its
//! entity ids and dice, its content, the zone level and the spawn a hit reads, the PvP and deaths
//! switches, and today's holdings, its players, mob bullets, effects and entity stores.
//!
//! The cascade's methods are [`Sim`]'s, in the modules they belong to: the hits' in `hits`, the
//! effects' in [`crate::effects`], the ability entities' in [`crate::ability_entities`] and the
//! mobs' tick in `crate::instance`. Those that reach the world's blocks take them as a [`Blocks`],
//! which borrows the instance's block fields alone, so that the sim changes beside them. The
//! instance keeps its doors: what the registry, troved and the tests call on it forwards here.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use super::{Bullet, Instance, Player};
use crate::ability_entities::EntitySpawn;
use crate::combat::Dice;
use crate::content::WorldContent;
use crate::effects::EffectStore;
use crate::entities::Entities;
use crate::events::{EntityId, EntityIds, Outgoing, SessionId, WorldEvent};
use crate::geom::Position;
use crate::motion::Blocks;
use crate::terrain::TerrainGenerator;
use crate::wear::BlockWear;

/// What the hit and effects cascade reads and writes (module docs).
pub(crate) struct Sim {
    /// The registry's entity ids.
    pub(crate) ids: EntityIds,
    /// The dice of the engine's hits, an effect's, a bullet's and an explosion's, and of the
    /// finder's random sort (ours: one per instance, seeded as the registry's; [`crate::combat`]).
    pub(crate) dice: Dice,
    /// The world's content.
    pub(crate) content: Arc<WorldContent>,
    /// The world's zone level, which a kill's experience grows with: 0 off an adventure ground.
    pub(crate) level: u32,
    /// Where players appear, which a knockout sends them to.
    pub(crate) spawn: Position,
    /// The world's PvP switch, the copy every hit decision reads, the strike's and the cascade's;
    /// [`Instance::set_pvp`] sets it with the world's stored record.
    pub(crate) pvp: bool,
    /// Whether a hit that takes a player to 0 kills it, else knocks it out: the registry's switch
    /// ([`crate::Registry::set_player_death`]), which it sets on every instance it holds and on
    /// each it opens ([`Instance::set_deaths`]), for every hit on a player.
    pub(crate) deaths: bool,
    /// Its players, in session order.
    pub(crate) players: BTreeMap<SessionId, Player>,
    /// The shooting mobs' bullets in flight (crate::mobs).
    pub(super) bullets: Vec<Bullet>,
    /// The effects its players, mobs and ability entities hold ([`crate::effects`]).
    pub(crate) effects: EffectStore,
    /// Its entities' component stores (`entities.rs`): its players' bullets and the ability
    /// entities in it ([`crate::ability_entities`]), and its mobs, the dead ones not yet gone among
    /// them ([`crate::mobs`]).
    pub(crate) ents: Entities,
    /// When the Shots of each player's last bullets arrived, at most
    /// `ability_entities::SHOTS_PER_SPACING`, the oldest first (`ability_entities::FIRE_SPACING`):
    /// the player store's at E8.
    pub(crate) last_fired: BTreeMap<EntityId, Vec<Instant>>,
    /// The damaged blocks, which the block tool and a projectile's block contacts wear
    /// ([`crate::wear`]).
    pub(crate) wear: BlockWear,
}

impl Sim {
    /// An empty sim of a world of `content` on `generator`'s terrain, its PvP switch `pvp`, its ids
    /// from `ids`, the registry's.
    pub(super) fn new(
        content: Arc<WorldContent>,
        ids: EntityIds,
        generator: &dyn TerrainGenerator,
        pvp: bool,
    ) -> Self {
        let level =
            super::ground_of(generator).map_or(0, |ground| u32::from(ground.world().tier.get()));
        Self {
            ids,
            dice: Dice::default(),
            content,
            level,
            spawn: generator.spawn(),
            pvp,
            deaths: true,
            players: BTreeMap::new(),
            bullets: Vec::new(),
            effects: EffectStore::new(),
            ents: Entities::default(),
            last_fired: BTreeMap::new(),
            wear: BlockWear::default(),
        }
    }

    /// `event` to every player present.
    pub(crate) fn to_all(&self, event: &WorldEvent) -> Vec<Outgoing> {
        self.players
            .keys()
            .map(|&to| Outgoing::new(to, event.clone()))
            .collect()
    }

    /// Takes the mob `id` away at `now` (rule 4 of `entities.rs`), telling nobody: where it was,
    /// `None` for one the instance does not keep. Each caller tells of the removal in its own
    /// order, and the mob's effects go silently at the next effects tick ([`crate::effects`]).
    pub(crate) fn remove_mob(&mut self, id: EntityId, now: Instant) -> Option<[f32; 3]> {
        let position = self.ents.brain.get(&id)?.ai.position(now);
        self.ents.despawn(id);
        Some(position)
    }

    /// The parts the effects change, borrowed apart ([`crate::effects`]).
    pub(crate) fn effect_parts(&mut self) -> crate::effects::Parts<'_> {
        crate::effects::Parts {
            store: &mut self.effects,
            ents: &mut self.ents,
            players: &mut self.players,
            content: &self.content,
            ids: &self.ids,
        }
    }

    /// The parts the effects read ([`crate::effects`]).
    pub(crate) fn effect_view(&self) -> crate::effects::View<'_> {
        crate::effects::View {
            store: &self.effects,
            ents: &self.ents,
            players: &self.players,
            content: &self.content,
        }
    }

    /// The parts the ability entities read ([`crate::ability_entities`]).
    pub(crate) fn entity_view(&self) -> crate::ability_entities::View<'_> {
        crate::ability_entities::View {
            ents: &self.ents,
            players: &self.players,
            content: &self.content,
            pvp: self.pvp,
        }
    }
}

impl Instance {
    /// The sim, with the world's blocks borrowed beside it ([`Blocks::new`]).
    pub(super) fn sim_and_blocks(&mut self) -> (&mut Sim, Blocks<'_>) {
        let blocks = Blocks::new(
            &self.config.bounds,
            &*self.generator,
            (&self.edits, &self.cornerstones),
            &self.content.blocks,
            self.is_open(),
        );
        (&mut self.sim, blocks)
    }

    /// The parts the ability entities read ([`Sim::entity_view`]).
    pub(crate) fn entity_view(&self) -> crate::ability_entities::View<'_> {
        self.sim.entity_view()
    }

    /// [`Sim::fire`] over the world's blocks.
    pub(crate) fn fire(&mut self, fire: crate::abilities::Fire, now: Instant) -> Vec<Outgoing> {
        let (sim, blocks) = self.sim_and_blocks();
        sim.fire(&blocks, fire, now)
    }

    /// Spawns the one ability entity `spawn` sets at `now` (crate::ability_entities; step 9's
    /// summon): what the players are told of its birth, of what its birth applied and spawned, and
    /// of what its first sweep hits.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a summon's icicle, docs/abilities-plan.md step 9")
    )]
    pub(crate) fn spawn_entity(&mut self, spawn: EntitySpawn, now: Instant) -> Vec<Outgoing> {
        let (sim, blocks) = self.sim_and_blocks();
        sim.spawn_at(&blocks, spawn, now, 0)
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

/// The unit tests' doors into the sim, which go when E8 moves those tests' setup onto the stores
/// (docs/ecs-plan.md).
#[cfg(test)]
impl Instance {
    pub(crate) fn tick_effects(&mut self, now: Instant) -> Vec<Outgoing> {
        self.sim.tick_effects(now)
    }

    pub(crate) fn tick_damage(&mut self, now: Instant) -> super::Landed {
        self.sim.tick_damage(now)
    }
}
