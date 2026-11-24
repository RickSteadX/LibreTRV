//! What the host counts of play for the telemetry (`crate::telemetry`, step TM4), summed across
//! players and never by account: the acts of data/metrics.yaml's feeds by world kind and tier,
//! the dungeons cleared by kit, the Shadow Tower floors cleared by floor and difficulty, and once
//! a `sample_every_s` its real players (`Seat::Client`; puppets are left out) by world, biome and
//! zone level, and class. A world is named by its kind and tier, a biome by its key, a class and
//! a kit by the game's names: no name, id or position leaves the host.

use std::collections::HashSet;
use std::time::Duration;

use trove_store::WorldId;
use trove_world::SessionId;
use trove_world::dungeon_runs::ChestRole;
use trove_world::dungeons::KitClass;
use trove_world::tower::Difficulty;

use super::{Seat, WorldHost};
use crate::telemetry::world_label;

/// A kit name kept as it is: the content's folder names, lower case.
const KIT_NAME_MAX: usize = 64;

impl WorldHost {
    /// Counts `n` of act `act` (data/metrics.yaml's feed name) of `session`'s player, a client's,
    /// in its world: an add on the tick.
    pub(super) fn count_act(&mut self, session: SessionId, act: &'static str, n: i64) {
        let Some(tally) = self.tally.as_mut() else {
            return;
        };
        let client = self
            .members
            .get(&session)
            .is_some_and(|m| m.seat == Seat::Client);
        let n = u64::try_from(n).unwrap_or(0);
        if let Some(world) = self.registry.world_of(session).filter(|_| client && n > 0) {
            tally.act(world, act, n);
        }
    }

    /// Counts a quest chest of `role` that credited `session`'s player, by its role.
    pub(super) fn count_chest_role(&mut self, session: SessionId, role: ChestRole) {
        if self.tally.is_none() {
            return;
        }
        let role = match role {
            ChestRole::Lair => "lair",
            ChestRole::Large => "large",
            ChestRole::Recipe => "recipe",
            ChestRole::QuestChest => "quest_chest",
            ChestRole::ShadowChest => "shadow_chest",
            ChestRole::Vault => "vault",
        };
        let world = self.label_of_session(session);
        if let Some(tally) = self.tally.as_mut() {
            tally.usage("chest", role, world, 1, 0);
        }
    }

    /// Counts the Shadow Tower floors `clears` tell of, once per run: the same clear goes to each
    /// player of the run's world, so a world's floor and difficulty count once per event batch.
    pub(super) fn count_floors(&mut self, clears: &[(SessionId, usize, Difficulty)]) {
        if self.tally.is_none() || clears.is_empty() {
            return;
        }
        let mut seen = HashSet::new();
        for &(session, floor, difficulty) in clears {
            let Some(world) = self.registry.world_of(session) else {
                continue;
            };
            if !seen.insert((world, floor, difficulty)) {
                continue;
            }
            let difficulty = match difficulty {
                Difficulty::Normal => "normal",
                Difficulty::Hard => "hard",
                Difficulty::Ultra => "ultra",
            };
            if let Some(tally) = self.tally.as_mut() {
                tally.usage("tower_floor", format!("{floor} {difficulty}"), None, 1, 0);
            }
        }
    }

    /// Gives the telemetry what the host counted of play since the last call, at the metrics
    /// copy: the acts by world, the dungeons cleared, and the players when a sample is due.
    pub(super) fn tally_usage(&mut self) {
        let every = Duration::from_secs(self.telemetry.thresholds().sample_every_s.max(1));
        let Some(tally) = self.tally.as_mut() else {
            return;
        };
        let acts = tally.take_acts();
        let due = tally.sample_due(every);
        for ((world, act), n) in acts {
            let label = self.label_of(world);
            if let Some(tally) = self.tally.as_mut() {
                tally.usage("act", act, label, n, 0);
            }
        }
        for (world, kit, class) in self.registry.take_dungeon_clears() {
            let kit = if kit.len() <= KIT_NAME_MAX
                && kit
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            {
                kit
            } else {
                "<other>".to_owned()
            };
            let label = self.label_of(world);
            if let Some(tally) = self.tally.as_mut() {
                tally.usage(
                    "dungeon_clear",
                    format!("{} {kit}", kit_class(class)),
                    label,
                    1,
                    0,
                );
            }
        }
        if let Some(since) = due {
            self.sample_players(since);
        }
    }

    /// One sample of the real players, standing for the `since` before it: the most in one world
    /// of each kind and tier (`players`, a peak; the same whichever thread runs which worlds), and
    /// their seconds by world kind, by biome and zone level where they stand (a world of no
    /// adventure ground by its kind), and by class.
    fn sample_players(&mut self, since: Duration) {
        let seconds = since.as_secs();
        let mut by_world: std::collections::BTreeMap<WorldId, (String, u64)> = Default::default();
        let mut uses = Vec::new();
        let clients = self.members.iter().filter(|(_, m)| m.seat == Seat::Client);
        for (session, _) in clients {
            let Some(world) = self.registry.world_of(*session) else {
                continue;
            };
            let Some(instance) = self.registry.instance(world) else {
                continue;
            };
            let label = world_label(instance.world());
            by_world
                .entry(world)
                .or_insert_with(|| (label.clone(), 0))
                .1 += 1;
            let Some(view) = instance.player(*session) else {
                continue;
            };
            let at = view.position;
            #[allow(clippy::cast_possible_truncation)] // a block column
            let biome = instance.adventure_ground().and_then(|ground| {
                let zone = ground.zone_at(at.x.floor() as i32, at.z.floor() as i32)?;
                let zone = ground.recipe().zones.get(zone)?;
                Some(format!("{} z{}", zone.biome.name(), zone.level.get()))
            });
            let classes = &self.registry.content().classes;
            let class = classes
                .get(view.class)
                .map_or("<other>", |entry| &entry.key);
            uses.push((
                "biome_s",
                biome.unwrap_or_else(|| label.clone()),
                label.clone(),
            ));
            uses.push(("class_s", class.to_owned(), label));
        }
        let Some(tally) = self.tally.as_mut() else {
            return;
        };
        for (label, players) in by_world.into_values() {
            tally.usage("players", label.clone(), None, 0, players);
            tally.usage("player_s", label, None, players * seconds, 0);
        }
        for (what, key, label) in uses {
            tally.usage(what, key, Some(label), seconds, 0);
        }
    }

    /// `session`'s world as the telemetry names it, when it is in one.
    fn label_of_session(&self, session: SessionId) -> Option<String> {
        self.label_of(self.registry.world_of(session)?)
    }

    /// `world` as the telemetry names it ([`world_label`]), when it is loaded.
    fn label_of(&self, world: WorldId) -> Option<String> {
        self.registry
            .instance(world)
            .map(|instance| world_label(instance.world()))
    }
}

/// A kit's class as data/kits.yaml names it.
fn kit_class(class: KitClass) -> &'static str {
    match class {
        KitClass::Lair => "lair",
        KitClass::Recipe => "recipe",
        KitClass::Crowd => "crowd",
        KitClass::Large => "large",
        KitClass::Outpost => "outpost",
        KitClass::Unused => "none",
    }
}
