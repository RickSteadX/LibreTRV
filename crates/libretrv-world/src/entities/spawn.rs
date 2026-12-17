//! The births ([`Birth`]) and [`Entities::spawn`], which fills a new entity's stores as its
//! birth says: `crate::entities`'s module docs hold the stores and the four rules.

use std::time::{Duration, Instant};

use libretrv_content::tables::{ALLY_TAG, Prefab};

use super::{Chain, Entities, Marked, Place, Spawned};
use crate::ability_entities::finder::STATIONARY_TARGET;
use crate::ability_entities::sweep::Body;
use crate::ability_entities::{
    Blast, EntitySpawn, Fall, Flight, InheritedStats, Minion, life_end, root_of,
};
use crate::allies::Follow;
use crate::combat::CombatStats;
use crate::dungeon_runs::RunProp;
use crate::effects::{MOB_TEAM, NO_CASTER, PLAYER_TEAM};
use crate::events::{EntityId, SessionId};
use crate::instance::Vitals;
use crate::mobs::parts::Parts;
use crate::mobs::{Mind, MobSeed, MobView};
use crate::stats::STAT_COUNT;

/// What kind of birth a spawn is, which says which stores it may fill (module docs). Its caller
/// resolves what the birth carries.
pub(crate) enum Birth<'a> {
    /// An ability entity's: its prefab, the spawn asked for, the stats it inherits, a fuse's sheet,
    /// the players told of it and its `held_end`.
    Ability {
        prefab: &'a Prefab,
        spawn: &'a EntitySpawn,
        stats: Option<InheritedStats>,
        sheet: Option<[f32; STAT_COUNT]>,
        told: Vec<SessionId>,
        born: Instant,
        held: Option<Instant>,
    },
    /// A minion's ([`crate::ability_entities`]): its prefab, the spawn asked for with its team
    /// settled, the 0x0E its birth sends, its vitals and brain, and the players told of it.
    Minion {
        prefab: &'a Prefab,
        spawn: &'a EntitySpawn,
        sheet: Box<[f32; STAT_COUNT]>,
        vitals: Vitals,
        minion: Minion,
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
    /// A dungeon prop's: its prefab (biomes.yaml's, when the content holds it), what it is and
    /// where it stands, and for one hits break its hits and what a hit takes (biomes.yaml's
    /// `chest_per_hit`).
    Prop {
        prefab: Option<&'a Prefab>,
        prop: RunProp,
        at: [f32; 3],
        vitals: Option<(f64, f64)>,
    },
    /// A stationary target's: where it stands, tagged [`STATIONARY_TARGET`], and what it goes
    /// with; nothing else (`crate::ability_entities::finder`).
    Marker { at: [f32; 3], with: Marked },
    /// An ally's: its NPC prefab (when the content holds it), where it comes and its follow
    /// state. It reads the prefab's team alone, never its AI, health, stats or body (allies
    /// never fight or get hit), and its player's entry names it (`crate::allies`).
    Ally {
        prefab: Option<&'a Prefab>,
        at: [f32; 3],
        follow: Follow,
    },
}

impl Entities {
    /// Whether a mob's chain casts the ability entity `spawn` asks for: one its caller marks so,
    /// or one whose chain's root is a mob, never a swing's.
    pub(crate) fn of_mob(&self, spawn: &EntitySpawn) -> bool {
        spawn.swing.is_none()
            && (spawn.mob || self.brain.contains_key(&root_of(self, spawn.caster)))
    }

    /// The chain the ability entity `spawn` asks for is of: a mob's as [`Entities::of_mob`]
    /// says, a summon's when a player roots it and its caster or its parent is a summon, else a
    /// player's.
    pub(crate) fn chain_of(&self, spawn: &EntitySpawn) -> Chain {
        let summoned =
            (spawn.parent.into_iter().chain([spawn.caster])).any(|id| self.is_summon(id));
        if self.of_mob(spawn) {
            Chain::Mob
        } else if summoned && self.session.contains_key(&root_of(self, spawn.caster)) {
            Chain::Summon
        } else {
            Chain::Player
        }
    }

    /// Whether the entity `id` is stamped a summon ([`Chain::Summon`]), as a minion a player roots
    /// is at its birth.
    pub(crate) fn is_summon(&self, id: EntityId) -> bool {
        self.spawned.get(&id).map(|s| s.chain) == Some(Chain::Summon)
    }

    /// Whether an effect `caster` cast onto `holder` is a summon's: its caster is a summon, or its
    /// holder is and one chain roots both (the owner's cast onto its minion; a mob's stays a
    /// mob's).
    pub(crate) fn summons(&self, caster: EntityId, holder: EntityId) -> bool {
        self.is_summon(caster)
            || (self.is_summon(holder) && root_of(self, caster) == root_of(self, holder))
    }

    /// Fills the stores of the entity `id`, drawn by the caller, as `birth` says (module docs): no
    /// id drawn, no one told.
    pub(crate) fn spawn(&mut self, id: EntityId, birth: Birth<'_>) {
        match birth {
            Birth::Mob { seed, view, born } => {
                if let Some(prefab) = &seed.prefab {
                    let spawned = Spawned {
                        prefab: prefab.path.clone(),
                        born,
                        trap: false,
                        mask: None,
                        chain: Chain::Player,
                        root: id,
                        parent: None,
                    };
                    self.spawned.insert(id, spawned);
                }
                // Its prefab's tags and its birth's, a prefab-less seed's too.
                let own = seed
                    .prefab
                    .as_ref()
                    .map_or(&[][..], |prefab| &prefab.tags[..]);
                let tags = [own, &seed.tags].concat();
                if !tags.is_empty() {
                    self.tags.insert(id, tags);
                }
                self.team.insert(id, seed.team);
                let hurt = seed
                    .health
                    .and_then(|now| Vitals::born(now, seed.max_health));
                self.vitals
                    .insert(id, hurt.unwrap_or_else(|| Vitals::full(seed.max_health)));
                self.stats.insert(id, seed.stats);
                self.holder.insert(id, ());
                self.body.insert(id, seed.body.clone());
                let parts = seed.prefab.as_deref().filter(|_| seed.boss);
                self.parts
                    .extend(parts.and_then(Parts::of).map(|parts| (id, parts)));
                self.brain.insert(id, Mind::new(view, seed, born));
            }
            Birth::Player { session, vitals } => {
                self.session.insert(id, session);
                self.team.insert(id, PLAYER_TEAM);
                self.vitals.insert(id, vitals);
                self.holder.insert(id, ());
                self.body.insert(id, Body::PLAYER);
            }
            Birth::Prop {
                prefab,
                prop,
                at,
                vitals,
            } => {
                self.place.insert(id, Place { at, yaw: None });
                if let Some((hits, loss)) = vitals {
                    self.vitals.insert(id, Vitals::fixed(hits, loss));
                }
                let team = prefab.and_then(|prefab| prefab.team);
                self.team.extend(team.map(|team| (id, team)));
                let rigid = prefab.and_then(|prefab| prefab.rigid_body.as_ref());
                let body = rigid.and_then(Body::of_prop);
                self.body.extend(body.map(|body| (id, body)));
                self.prop.insert(id, prop);
            }
            Birth::Marker { at, with } => {
                self.place.insert(id, Place { at, yaw: None });
                self.tags.insert(id, vec![STATIONARY_TARGET.to_owned()]);
                self.marker.insert(id, with);
            }
            Birth::Ally { prefab, at, follow } => {
                let yaw = Some(0.0);
                self.place.insert(id, Place { at, yaw });
                let team = prefab.and_then(|prefab| prefab.team);
                self.team.insert(id, team.unwrap_or(PLAYER_TEAM));
                // It holds effects a finder of allies puts on it, and its tag (`crate::allies`).
                self.tags.insert(id, vec![ALLY_TAG.to_owned()]);
                self.holder.insert(id, ());
                self.ally.insert(id, follow);
            }
            Birth::Minion {
                prefab,
                spawn,
                sheet,
                vitals,
                minion,
                told,
                born,
            } => {
                let (path, trap, mask) = (prefab.path.clone(), spawn.trap, spawn.mask);
                // A player's minion is a summon; a mob's (an affix turret) is not.
                let root = root_of(self, spawn.caster);
                let chain = if self.session.contains_key(&root) {
                    Chain::Summon
                } else {
                    Chain::Player
                };
                self.spawned.insert(
                    id,
                    Spawned {
                        prefab: path,
                        born,
                        trap,
                        mask,
                        chain,
                        root,
                        parent: spawn.parent,
                    },
                );
                let (at, yaw) = (spawn.position, spawn.yaw);
                self.place.insert(id, Place { at, yaw });
                self.owner.insert(id, spawn.caster);
                self.team.insert(id, spawn.team.unwrap_or(PLAYER_TEAM));
                self.told.insert(id, told);
                self.stats.insert(id, CombatStats::from_values(*sheet));
                self.vitals.insert(id, vitals);
                if !prefab.tags.is_empty() {
                    self.tags.insert(id, prefab.tags.clone());
                }
                if prefab.at_spawn.is_some() {
                    self.holder.insert(id, ());
                }
                let body = prefab.rigid_body.as_ref().and_then(Body::of);
                self.body.extend(body.map(|body| (id, body)));
                if let Some(at) = life_end(prefab, born) {
                    self.lifetime.insert(id, at);
                }
                self.hides(id, prefab, spawn.caster);
                let parts = Parts::of_minion(prefab, spawn.caster);
                self.parts.extend(parts.map(|parts| (id, parts)));
                self.minion.insert(id, minion);
            }
            Birth::Ability {
                prefab,
                spawn,
                stats,
                sheet,
                told,
                born,
                held,
            } => {
                let (path, trap, mask) = (prefab.path.clone(), spawn.trap, spawn.mask);
                let chain = self.chain_of(spawn);
                let root = root_of(self, spawn.caster);
                self.spawned.insert(
                    id,
                    Spawned {
                        prefab: path,
                        born,
                        trap,
                        mask,
                        chain,
                        root,
                        parent: spawn.parent,
                    },
                );
                let (at, yaw) = (spawn.position, spawn.yaw);
                self.place.insert(id, Place { at, yaw });
                self.owner.insert(id, spawn.caster);
                self.told.insert(id, told);
                let inherited = stats.map(|stats| (id, CombatStats::from_values(*stats.values)));
                self.stats.extend(inherited);
                if let Some(sheet) = sheet {
                    self.vitals.insert(id, Vitals::full(f64::from(sheet[2])));
                    self.stats.insert(id, CombatStats::from_values(sheet));
                }
                let players = self.session.contains_key(&root);
                // A body on the mob team the world bore (a trap's spawn cast by no one: a live
                // plant, `crate::live_plants`) takes the players' hits as such a fuse does.
                let worlds = trap
                    && spawn.caster == NO_CASTER
                    && prefab.team == Some(MOB_TEAM)
                    && prefab.is_body();
                if (players && prefab.on_mob_side()) || worlds {
                    self.sided.insert(id, prefab.clamp);
                    let body = prefab.rigid_body.as_ref().and_then(Body::of);
                    self.body.extend(body.map(|body| (id, body)));
                }
                if !prefab.tags.is_empty() {
                    self.tags.insert(id, prefab.tags.clone());
                }
                if prefab.at_spawn.is_some() {
                    self.holder.insert(id, ());
                }
                self.hides(id, prefab, spawn.caster);
                if let Some(projectile) = &prefab.projectile {
                    let flight = Flight::new(prefab, projectile, spawn);
                    self.projectile.insert(id, flight);
                } else if prefab.explosion.is_some() {
                    self.blast.insert(id, Blast { spent: false });
                } else if spawn.velocity != [0.0; 3] {
                    self.fall.insert(id, Fall::new(prefab, spawn));
                }
                // One that neither flies nor blasts goes at its spawner's f8 where that is set, in
                // place of its 0x142 (OBSERVED 103-463 capture: the Dreadnought's burns
                // at their f8's 30 s against their 0x142's 20, 8 of 8, its ring at its f8's 10
                // against 15, 3 of 3; the first-timer reading of the exe does not hold, why
                // UNKNOWN), else a mob's chain's at its held end, a blast that stays among them.
                let removes = prefab
                    .explosion
                    .as_deref()
                    .is_none_or(|blast| blast.removes);
                let mob = chain == Chain::Mob;
                let blasts = self.blast.contains_key(&id) && (removes || !mob);
                let still = !self.projectile.contains_key(&id) && !blasts;
                let lasts = spawn.lasts.filter(|_| still);
                let lasts = lasts
                    .and_then(|secs| born.checked_add(Duration::try_from_secs_f64(secs).ok()?));
                let held = held.filter(|_| still && mob);
                let own = lasts.or_else(|| life_end(prefab, born));
                if let Some(at) = own.or(held) {
                    self.lifetime.insert(id, at);
                }
            }
        }
    }

    /// The 0x216 of `id`, born of `prefab` cast by `caster`: its hide, set in its caster's flags or
    /// its own as its f2 says. Its owner is the one `owner` holds, its caster, not the root (ours).
    fn hides(&mut self, id: EntityId, prefab: &Prefab, caster: EntityId) {
        if let Some(own) = prefab.holder_hide.filter(|own| own.hide.hides) {
            let on = if own.owners { caster } else { id };
            self.hide.insert(id, (on, own.hide));
        }
    }
}
