//! The births ([`Birth`]) and [`Entities::spawn`], which fills a new entity's stores as its
//! birth says: `crate::entities`'s module docs hold the stores and the four rules.

use std::time::Instant;

use trove_content::tables::Prefab;

use super::{Entities, Place, Spawned};
use crate::ability_entities::sweep::Body;
use crate::ability_entities::{Blast, EntitySpawn, Flight, InheritedStats, life_end};
use crate::combat::CombatStats;
use crate::effects::{MOB_TEAM, PLAYER_TEAM};
use crate::events::{EntityId, SessionId};
use crate::instance::Vitals;
use crate::mobs::{Mind, MobSeed, MobView};

/// What kind of birth a spawn is, which says which stores it may fill (module docs). Its caller
/// resolves what the birth carries.
pub(crate) enum Birth<'a> {
    /// An ability entity's: its prefab, the spawn asked for, the stats it inherits and the players
    /// told of it. It reads the prefab's tags, 0x140, 0xAE with its gravity, 0xB2 and 0x142, never
    /// its team (which goes out with its birth alone), health, stats, AI, sequences or body.
    Ability {
        prefab: &'a Prefab,
        spawn: &'a EntitySpawn,
        stats: Option<InheritedStats>,
        told: Vec<SessionId>,
        born: Instant,
    },
    /// A mob's: its seed (with its prefab, when it has one) and its birth record, which the
    /// caller settled and numbered. Its body is its seed's.
    Mob {
        seed: &'a MobSeed,
        view: MobView,
        born: Instant,
    },
    /// A player's: its session and its vitals as it arrives; the rest of it is the sim's player
    /// store's, keyed by session (`instance::Sim::add_player`).
    Player { session: SessionId, vitals: Vitals },
}

impl Entities {
    /// Fills the stores of the entity `id`, drawn by the caller, as `birth` says (module docs): no
    /// id drawn, no one told.
    pub(crate) fn spawn(&mut self, id: EntityId, birth: Birth<'_>) {
        match birth {
            Birth::Mob { seed, view, born } => {
                if let Some(prefab) = &seed.prefab {
                    let path = prefab.path.clone();
                    self.spawned.insert(id, Spawned { prefab: path, born });
                    if !prefab.tags.is_empty() {
                        self.tags.insert(id, prefab.tags.clone());
                    }
                }
                self.team.insert(id, MOB_TEAM);
                self.vitals.insert(id, Vitals::full(seed.max_health));
                self.stats.insert(id, seed.stats);
                self.holder.insert(id, ());
                self.body.insert(id, seed.body);
                self.brain.insert(id, Mind::new(view, seed, born));
            }
            Birth::Player { session, vitals } => {
                self.session.insert(id, session);
                self.team.insert(id, PLAYER_TEAM);
                self.vitals.insert(id, vitals);
                self.holder.insert(id, ());
                self.body.insert(id, Body::PLAYER);
            }
            Birth::Ability {
                prefab,
                spawn,
                stats,
                told,
                born,
            } => {
                let path = prefab.path.clone();
                self.spawned.insert(id, Spawned { prefab: path, born });
                let (at, yaw) = (spawn.position, spawn.yaw);
                self.place.insert(id, Place { at, yaw });
                self.owner.insert(id, spawn.caster);
                self.told.insert(id, told);
                let inherited = stats.map(|stats| (id, CombatStats::from_values(*stats.values)));
                self.stats.extend(inherited);
                if !prefab.tags.is_empty() {
                    self.tags.insert(id, prefab.tags.clone());
                }
                if prefab.at_spawn.is_some() {
                    self.holder.insert(id, ());
                }
                if let Some(projectile) = &prefab.projectile {
                    let flight = Flight::new(prefab, projectile, spawn);
                    self.projectile.insert(id, flight);
                } else if prefab.explosion.is_some() {
                    self.blast.insert(id, Blast { spent: false });
                }
                if let Some(at) = life_end(prefab, born) {
                    self.lifetime.insert(id, at);
                }
            }
        }
    }
}
